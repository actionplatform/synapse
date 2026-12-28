import assert from "node:assert/strict";
import { spawn as launch } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { after, before, test } from "node:test";

import { Agent } from "../../src/worker/agent.js";
import { createKey } from "../../src/worker/client.js";
import { directory, probe, spawn } from "./support.mjs";

const { SYNAPSE_BIN: synapse, EXAMPLE_WASM: example, PATH } = process.env;
const admin = createKey();
const events = [];

let server;
let base;
let agent;

async function api(method, path, body, headers = {}) {
  const response = await fetch(base + path, { method, body, headers: { authorization: `Bearer ${admin}`, ...headers } });

  assert.ok(response.ok, `${method} ${path}: ${response.status}`);

  return response;
}

async function submit(job, mode, limits = {}) {
  const { sha } = await (await api("PUT", "/v1/modules", probe)).json();
  const task = {
    job_id: job,
    module_sha: sha,
    args: ["probe", mode],
    input_names: ["a b.txt"],
    limits: { memory_mb: 64, fuel: 1, timeout_secs: 60, ...limits },
  };
  const created = await api("POST", "/v1/tasks", JSON.stringify(task), { "content-type": "application/json" });
  const { task_id: id } = await created.json();

  await api("PUT", `/v1/tasks/${id}/inputs/a%20b.txt`, "one");
  await api("POST", `/v1/tasks/${id}/ready`);

  return id;
}

async function until(check) {
  const deadline = Date.now() + 60_000;

  while (Date.now() < deadline) {
    const value = await check();

    if (value) {
      return value;
    }

    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  return assert.fail("took too long");
}

async function finished(job) {
  return until(async () => {
    const info = await (await api("GET", `/v1/jobs/${job}`)).json();

    return info.done + info.failed === info.total && info.tasks[0];
  });
}

before(async () => {
  server = launch(synapse, ["server", "--bind", "127.0.0.1:0"], {
    env: { PATH, HOME: directory },
    stdio: ["ignore", "pipe", "inherit"],
  });

  base = await new Promise((resolve) => {
    server.stdout.on("data", (data) => {
      const address = /listening on (\S+)/.exec(data);

      if (address) {
        resolve(`http://${address[1]}`);
      }
    });
  });

  const owner = JSON.stringify({ email: "worker@example.com", password: "a password for tests" });
  const { join_token: token } = await (await api("POST", "/v1/cluster", owner)).json();

  agent = new Agent({
    base,
    join: token,
    key: createKey(),
    name: "tab",
    slots: 2,
    memoryMb: 256,
    spawn,
    onEvent: (event) => events.push(event),
  });
  agent.run();
});

after(() => {
  agent?.stop();
  server?.kill();
});

test("the server serves the page and every file it imports", async () => {
  const page = await fetch(`${base}/join`);

  assert.equal(page.status, 200);
  assert.match(page.headers.get("content-security-policy"), /frame-ancestors 'none'/);

  const seen = new Set();
  const visit = async (path) => {
    if (seen.has(path)) {
      return;
    }

    seen.add(path);

    const response = await fetch(base + path);
    const source = await response.text();

    assert.equal(response.status, 200, path);

    for (const [, name] of source.matchAll(/^import .* from ["'](\..*)["'];$/gm)) {
      await visit(new URL(name, base + path).pathname);
    }
  };

  for (const [, path] of (await page.text()).matchAll(/(?:src|href)="(\/[^"]+)"/g)) {
    await visit(path);
  }

  await visit("/worker/task-worker.js");

  const task = await fetch(`${base}/worker/task-worker.js`);

  assert.ok(seen.has("/worker/vendor/noble-hashes/_u64.js"));
  assert.doesNotMatch(task.headers.get("content-security-policy"), /connect-src/);
  assert.equal((await fetch(`${base}/worker/lib.rs`)).status, 404);
});

test("does not send again a file the browser holds", async () => {
  for (const path of ["/join", "/worker/agent.js"]) {
    const first = await fetch(base + path);
    const etag = first.headers.get("etag");
    const again = await fetch(base + path, { headers: { "if-none-match": etag } });

    assert.equal(again.status, 304, path);
    assert.equal(await again.text(), "");
    assert.equal(again.headers.get("content-security-policy"), first.headers.get("content-security-policy"));
    assert.equal((await fetch(base + path, { headers: { "if-none-match": '"other"' } })).status, 200);
  }
});

test("joins as a browser node without a shell", async () => {
  const node = await until(async () => (await (await api("GET", "/v1/nodes")).json())[0]);

  assert.equal(node.os, "browser");
  assert.equal(node.shell, false);
  assert.deepEqual(node.labels, ["browser"]);
});

test("runs a task and sends its output", async () => {
  const id = await submit("files", "files");
  const task = await finished("files");

  assert.equal(task.outcome, "Completed");
  assert.equal(await (await api("GET", `/v1/tasks/${id}/outputs/list.txt`)).text(), "a b.txt=one\nend\n");
});

test("stops a task at its time limit and goes on with the next ones", async () => {
  await submit("loop", "loop", { timeout_secs: 1 });

  const task = await finished("loop");

  assert.equal(task.status, "failed");
  assert.equal(task.outcome, "TimedOut");

  await submit("later", "exit");

  assert.equal((await finished("later")).outcome, "Exited(3)");
});

test("takes nothing while the page is hidden", async () => {
  agent.setActive(false);
  await submit("hidden", "time");
  await new Promise((resolve) => setTimeout(resolve, 1500));

  const [task] = (await (await api("GET", "/v1/jobs/hidden")).json()).tasks;

  assert.equal(task.status, "pending");

  agent.setActive(true);

  assert.equal((await finished("hidden")).outcome, "Completed");
});

test("runs the image example sent with the command line", { skip: !example }, async () => {
  const pixel =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
  const input = join(directory, "images");
  const output = join(directory, "resized");

  mkdirSync(input);
  writeFileSync(join(input, "a.png"), Buffer.from(pixel, "base64"));

  const options = ["--server", base, "--token", admin, "--module", example, "--input", input, "--out", output];
  const command = launch(synapse, ["submit", "--memory-mb", "128", ...options], { stdio: "inherit" });
  const code = await new Promise((resolve) => command.on("exit", resolve));

  assert.equal(code, 0);
  assert.equal(readFileSync(join(output, "a.png")).subarray(1, 4).toString(), "PNG");
});

test("a revoked browser is refused and stops", async () => {
  const [node] = await (await api("GET", "/v1/nodes")).json();

  await api("POST", `/v1/nodes/${node.key}/revoke`);
  await until(() => events.some((event) => event.type === "refused"));

  assert.equal(agent.stopped, true);
});
