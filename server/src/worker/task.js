import { Directory, File, Quota } from "./files.js";
import { capMemory } from "./limits.js";
import { Exit, Wasi } from "./wasi.js";

function outcomeOf(error) {
  if (error instanceof Exit) {
    return error.code === 0 ? "Completed" : `Exited(${error.code | 0})`;
  }

  return `Trapped(${JSON.stringify(String(error?.message ?? error))})`;
}

/** Runs a module to its end. Blocks the thread, so it belongs in a worker that can be terminated. */
export function runTask({ module, args, inputs, memoryBytes }) {
  const quota = new Quota(memoryBytes);
  const input = new Directory(false);
  const output = new Directory(true);
  let wasi;
  let instance;

  try {
    for (const [name, bytes] of inputs) {
      input.entries.set(name, new File(quota, bytes));
    }

    wasi = new Wasi({ args, input, output, quota });
    instance = new WebAssembly.Instance(new WebAssembly.Module(capMemory(module, memoryBytes)), wasi.imports());
  } catch (error) {
    return { outcome: `runtime error: ${error?.message ?? error}`, outputs: [] };
  }

  let outcome = "Completed";

  try {
    wasi.start(instance);
  } catch (error) {
    outcome = outcomeOf(error);
  }

  const files = outcome === "Completed" ? [...output.entries] : [];
  const outputs = files.filter(([, node]) => node instanceof File).map(([name, file]) => [name, file.bytes().slice()]);

  return { outcome, outputs };
}
