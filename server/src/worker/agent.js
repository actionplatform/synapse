import { Client, Rejected, digest, wait } from "./client.js";

export const PROTOCOL_VERSION = 1;
const HEARTBEAT_MS = 10_000;
const POLL_SECS = 25;
const MIB = 1024 * 1024;
const CACHED_MODULES = 4;
const PARALLEL_INPUTS = 4;
const START_MS = 60_000;
const MAX_TIMER_MS = 2 ** 31 - 1;

function safeName(name) {
  return name !== "" && name !== "." && name !== ".." && !/[/\\:]/.test(name);
}

/** Takes tasks from the server and runs each one in its own worker. */
export class Agent {
  constructor({ base, join, key, name, slots, memoryMb, spawn, onEvent = () => {} }) {
    this.client = new Client(base, join, key);
    this.name = name;
    this.slots = slots;
    this.memoryMb = memoryMb;
    this.spawn = spawn;
    this.onEvent = onEvent;
    this.modules = new Map();
    this.running = new Map();
    this.active = true;
    this.stopped = false;
    this.agentId = null;
    this.wake = () => {};
    this.polling = new AbortController();
  }

  /** Works until `stop` is called. */
  async run() {
    let delay = 1000;

    while (!this.stopped) {
      if (!this.active || this.running.size >= this.slots) {
        await new Promise((resolve) => (this.wake = resolve));
        continue;
      }

      this.polling = new AbortController();
      const { signal } = this.polling;

      try {
        if (this.agentId === null) {
          await this.register(signal);
        }

        const assignment = await this.client.next(this.agentId, POLL_SECS, signal);

        if (delay > 1000) {
          delay = 1000;
          this.onEvent({ type: "online" });
        }

        if (assignment) {
          this.start(assignment);
        }
      } catch (error) {
        if (signal.aborted) {
          continue;
        }

        if (error instanceof Rejected && error.status === 404) {
          this.agentId = null;
          continue;
        }

        if (error instanceof Rejected && [401, 409, 426].includes(error.status)) {
          this.stopped = true;
          this.onEvent({ type: "refused", error });

          return;
        }

        this.onEvent({ type: "offline", error });
        await wait(delay, signal);
        delay = Math.min(delay * 2, 15_000);
      }
    }
  }

  async register(signal) {
    const request = {
      protocol: PROTOCOL_VERSION,
      name: this.name,
      os: "browser",
      arch: "wasm32",
      cpus: this.slots,
      memory_mb: this.memoryMb,
      shell: false,
      labels: ["browser"],
    };

    this.agentId = await this.client.register(request, signal);
    this.onEvent({ type: "registered", agentId: this.agentId });
  }

  /** While inactive, the running tasks go on and no new one is taken. */
  setActive(active) {
    this.active = active;

    if (!active) {
      this.polling.abort();
    }

    this.wake();
  }

  stop() {
    this.stopped = true;
    this.polling.abort();
    this.wake();

    for (const task of this.running.values()) {
      task.cancel.abort();
    }

    if (this.agentId !== null) {
      this.client.leave(this.agentId).catch(() => {});
      this.agentId = null;
    }
  }

  start(assignment) {
    const task = { cancel: new AbortController() };
    const id = `${assignment.task_id}-${assignment.attempt_id}`;

    this.running.set(id, task);
    this.onEvent({ type: "started", taskId: assignment.task_id });

    this.execute(assignment, task.cancel)
      .then((report) => this.onEvent({ type: "finished", taskId: assignment.task_id, ...report }))
      .catch((error) => this.onEvent({ type: "dropped", taskId: assignment.task_id, error }))
      .finally(() => {
        this.running.delete(id);
        this.wake();
      });
  }

  async execute(assignment, cancel) {
    const taskId = assignment.task_id;
    const agentId = this.agentId;
    const attemptId = assignment.attempt_id;

    let completing = false;

    const beat = setInterval(() => {
      this.client.heartbeat(taskId, agentId, attemptId).catch((error) => {
        if (!completing && error instanceof Rejected && [401, 403, 404, 409].includes(error.status)) {
          cancel.abort();
        }
      });
    }, HEARTBEAT_MS);

    let elapsed = 0;
    let report;

    try {
      const prepared = await this.prepare(assignment).catch((error) => ({ error }));

      if (prepared.error) {
        report = { outcome: `prepare failed: ${prepared.error.message}`, outputs: [] };
      } else {
        const started = performance.now();

        report = await this.isolate(prepared, assignment.limits.timeout_secs, cancel.signal);
        elapsed = Math.round(performance.now() - started);
      }

      if (cancel.signal.aborted) {
        throw new Error("the task was cancelled");
      }

      try {
        for (const [name, bytes] of report.outputs) {
          await this.client.output(taskId, agentId, attemptId, name, bytes, cancel.signal);
        }
      } catch (error) {
        if (cancel.signal.aborted) {
          throw new Error("the task was cancelled");
        }

        report.outcome = `upload failed: ${error.message}`;
      }

      const completion = {
        agent_id: agentId,
        attempt_id: attemptId,
        outcome: report.outcome,
        completed: report.outcome === "Completed",
        fuel_used: 0,
        elapsed_ms: elapsed,
      };

      completing = true;
      await this.client.complete(taskId, completion, cancel.signal);
    } finally {
      clearInterval(beat);
    }

    return { outcome: report.outcome, elapsed };
  }

  async prepare(assignment) {
    if (assignment.command) {
      throw new Error("a browser does not run commands");
    }

    const memoryBytes = Math.min(assignment.limits.memory_mb, this.memoryMb) * MIB;

    for (const name of assignment.input_names) {
      if (!safeName(name)) {
        throw new Error(`unsafe file name ${JSON.stringify(name)}`);
      }
    }

    const [module, inputs] = await Promise.all([
      this.module(assignment.module_sha),
      this.inputs(assignment.task_id, assignment.input_names, memoryBytes),
    ]);

    return { module, args: assignment.args, inputs, memoryBytes };
  }

  async inputs(taskId, names, memoryBytes) {
    const inputs = new Array(names.length);
    let left = memoryBytes;
    let next = 0;
    let failed = false;

    const take = async () => {
      while (!failed && next < names.length) {
        const index = next;

        next += 1;

        try {
          const bytes = await this.client.input(taskId, names[index]);

          left -= bytes.length;

          if (left < 0) {
            throw new Error("the inputs are larger than the memory of the task");
          }

          inputs[index] = [names[index], bytes];
        } catch (error) {
          failed = true;
          throw error;
        }
      }
    };

    await Promise.all(Array.from({ length: PARALLEL_INPUTS }, take));

    return inputs;
  }

  async module(sha) {
    let bytes = this.modules.get(sha);

    if (!bytes) {
      bytes = await this.client.module(sha);

      if ((await digest(bytes)) !== sha) {
        throw new Error("the module does not match its hash");
      }
    }

    this.modules.delete(sha);
    this.modules.set(sha, bytes);

    if (this.modules.size > CACHED_MODULES) {
      this.modules.delete(this.modules.keys().next().value);
    }

    return bytes;
  }

  isolate(task, timeoutSecs, signal) {
    return new Promise((resolve) => {
      const worker = this.spawn();
      let timer = setTimeout(() => finish({ outcome: "runtime error: the worker did not start", outputs: [] }), START_MS);

      const finish = (report) => {
        clearTimeout(timer);
        signal.removeEventListener("abort", cancelled);
        worker.terminate();
        resolve(report);
      };

      const cancelled = () => finish({ outcome: "cancelled", outputs: [] });

      worker.onerror = (event) => {
        finish({ outcome: `runtime error: ${event.message ?? "the worker stopped"}`, outputs: [] });
      };

      worker.onmessage = ({ data }) => {
        if (!data.ready) {
          finish(data);

          return;
        }

        clearTimeout(timer);
        timer = setTimeout(
          () => finish({ outcome: "TimedOut", outputs: [] }),
          Math.min(timeoutSecs * 1000, MAX_TIMER_MS),
        );
        worker.postMessage(task);
      };

      signal.addEventListener("abort", cancelled);

      if (signal.aborted) {
        cancelled();
      }
    });
  }
}
