import assert from "node:assert/strict";
import { test } from "node:test";

import { capMemory } from "../../src/worker/limits.js";
import { runTask } from "../../src/worker/task.js";
import { probe } from "./support.mjs";

const MIB = 1024 * 1024;
const MAGIC = [0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
const text = (value) => new TextEncoder().encode(value);

function run(mode, options = {}) {
  return runTask({ module: probe, args: ["probe", mode], inputs: [], memoryBytes: 32 * MIB, ...options });
}

test("reads the inputs and returns the files left in /out", () => {
  const inputs = [
    ["b.txt", text("two")],
    ["a.txt", text("one")],
  ];
  const { outcome, outputs } = run("files", { inputs });
  const files = Object.fromEntries(outputs.map(([name, bytes]) => [name, new TextDecoder().decode(bytes)]));

  assert.equal(outcome, "Completed");
  assert.deepEqual(files, { "list.txt": "a.txt=one\nb.txt=two\nend\n", "moved.txt": "0123456789" });
});

test("a task cannot change /in, leave its directories, use the network or see variables", () => {
  assert.equal(run("isolation", { inputs: [["a.txt", text("one")]] }).outcome, "Completed");
});

test("sleeps and reads the clock", () => {
  assert.equal(run("time").outcome, "Completed");
});

test("reports the exit code", () => {
  assert.deepEqual(run("exit"), { outcome: "Exited(3)", outputs: [] });
});

test("a task stops when it asks for more memory than its limit", () => {
  assert.match(run("memory").outcome, /^Trapped\(/);
});

test("a module that starts above the limit does not run", () => {
  assert.match(run("exit", { memoryBytes: MIB }).outcome, /more memory than the task allows/);
});

test("the files of a task are limited too", () => {
  assert.equal(run("disk").outcome, "Exited(9)");
});

test("the memory limit replaces a missing or a larger maximum, and keeps a smaller one", async () => {
  const exported = [7, 5, 1, 1, 0x6d, 2, 0];

  for (const [section, pages] of [
    [[5, 3, 1, 0, 1], 200],
    [[5, 5, 1, 1, 1, 0x80, 0x08], 200],
    [[5, 4, 1, 1, 1, 3], 3],
  ]) {
    const module = capMemory(new Uint8Array([...MAGIC, ...section, ...exported]), 200 * 65536);
    const { instance } = await WebAssembly.instantiate(module);
    const memory = instance.exports.m;

    assert.equal(memory.grow(pages - 1), 1);
    assert.throws(() => memory.grow(1));
  }
});

test("refuses shared memory and broken modules", () => {
  const shared = new Uint8Array([...MAGIC, 5, 4, 1, 3, 1, 2]);

  assert.throws(() => capMemory(shared, MIB), /not supported/);
  assert.match(run("exit", { module: text("not a module at all") }).outcome, /^runtime error/);
});
