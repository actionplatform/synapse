import assert from "node:assert/strict";
import { test } from "node:test";

import { columns, layout } from "@/features/workflows/graph";
import { check, describe } from "@/features/workflows/validate";
import { runWorkflow } from "@/lib/jobs";

const job = (needs = "") => `\n    ${needs ? `needs: ${needs}\n    ` : ""}steps:\n      - run: echo ok`;

const PARALLEL = `jobs:
  build:${job()}
  unit:${job("build")}
  integration:${job("build")}
  package:${job("[unit, integration]")}
  deploy:${job("package")}
`;

const nodes = (text: string) => check(text).plan.stages.map(([name, stage]) => ({ name, needs: stage.needs }));

test("groups parallel stages in one column", () => {
  assert.deepEqual(columns(nodes(PARALLEL)), [["build"], ["unit", "integration"], ["package"], ["deploy"]]);
});

test("draws one edge per dependency and nothing else", () => {
  const edges = layout(nodes(PARALLEL), 1600).edges.map((edge) => `${edge.from}>${edge.to}`);

  assert.deepEqual(edges, ["build>unit", "build>integration", "unit>package", "integration>package", "package>deploy"]);
});

test("routes a skipping dependency below the cards between", () => {
  const graph = layout([{ name: "a", needs: [] }, { name: "b", needs: ["a"] }, { name: "c", needs: ["a", "b"] }], 1200);

  assert.ok(graph.height > 112);
});

test("keeps a long pipeline readable and scrollable", () => {
  const chain = Array.from({ length: 100 }, (_, index) => ({ name: `s${index}`, needs: index ? [`s${index - 1}`] : [] }));
  const graph = layout(chain, 1200);

  assert.equal(graph.cardWidth, 260);
  assert.ok(graph.width > 30000);
});

test("reports the line of an unknown dependency", () => {
  const { problem } = check(`jobs:\n  test:${job("compile")}\n`);

  assert.equal(describe(problem!), 'Line 3, column 12: Stage "test" depends on unknown stage "compile".');
});

test("reports the position of broken YAML", () => {
  const { problem } = check("jobs:\n  build:\n    steps: [\n");

  assert.ok(problem?.line);
});

test("reads the retries of a stage", () => {
  const text = (retries: string) => `jobs:\n  a:\n    retries: ${retries}\n    steps:\n      - run: echo\n`;

  assert.equal(check(text("2")).plan.stages[0][1].retries, 2);
  assert.match(check(text("11")).problem!.message, /retries/);
});

test("reads the CPUs of a stage", () => {
  const text = (cpu: string) => `jobs:\n  a:\n    cpu: ${cpu}\n    steps:\n      - run: echo\n`;

  assert.equal(check(text("1.5")).plan.stages[0][1].cpus, 1.5);
  assert.match(check(text("lots")).problem!.message, /invalid cpu/);
});

test("sends the whole workflow in one request", async (context) => {
  const sent: { path: string; body: any }[] = [];

  Object.assign(globalThis, { localStorage: { getItem: () => "token" } });
  context.mock.method(globalThis, "fetch", async (path: string, init: RequestInit) => {
    sent.push({ path, body: JSON.parse(String(init.body)) });

    return Response.json({ id: "wf-1" });
  });

  const { stages } = check(`jobs:\n  build:${job()}\n  test:\n    needs: build\n    image: node:22\n    shards: 2\n    retries: 1\n    cpu: 0.5\n    avoid: on-battery\n    tolerates: [gpu]\n    steps:\n      - run: npm test\n`).plan;

  assert.equal(await runWorkflow(stages), "wf-1");
  assert.equal(sent.length, 1);
  assert.equal(sent[0].path, "/v1/workflows");
  assert.deepEqual(sent[0].body.stages[1], {
    name: "test",
    needs: ["build"],
    when: "success",
    optional: false,
    groups: [],
    reports: false,
    shards: 2,
    command: "npm test",
    runs_on: ["docker"],
    image: "node:22",
    env: {},
    memory_mb: 0,
    timeout_secs: 3600,
    retries: 1,
    cpu_millis: 500,
    avoid: ["on-battery"],
    tolerates: ["gpu"],
  });
});

test("rejects cycles, missing steps and bad shard counts", () => {
  assert.match(check(`jobs:\n  a:${job("b")}\n  b:${job("a")}\n`).problem!.message, /cycle/);
  assert.match(check("jobs:\n  a:\n    image: alpine\n").problem!.message, /no steps/);
  assert.match(check(`jobs:\n  a:\n    shards: many\n    steps:\n      - run: echo\n`).problem!.message, /shards/);
});
