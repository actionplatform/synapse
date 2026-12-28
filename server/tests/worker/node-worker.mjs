import { parentPort } from "node:worker_threads";

globalThis.self = { postMessage: (message, transfer) => parentPort.postMessage(message, transfer) };
parentPort.on("message", (data) => self.onmessage({ data }));

await import("../../src/worker/task-worker.js");
