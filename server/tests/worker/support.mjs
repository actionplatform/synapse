import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";

const here = (name) => fileURLToPath(new URL(name, import.meta.url));

export const directory = mkdtempSync(join(tmpdir(), "synapse-worker-"));

const probePath = join(directory, "probe.wasm");

execFileSync("rustc", ["--edition=2021", "--target=wasm32-wasip1", "-O", "-o", probePath, here("probe.rs")]);

export const probe = new Uint8Array(readFileSync(probePath));

/** A Node thread with the interface of a browser worker. */
export function spawn() {
  const thread = new Worker(here("node-worker.mjs"));
  const worker = { postMessage: (data) => thread.postMessage(data), terminate: () => thread.terminate() };

  thread.on("message", (data) => worker.onmessage({ data }));
  thread.on("error", (error) => worker.onerror(error));

  return worker;
}
