# Runtime and sandbox

The `synapse-runtime` crate (`client/runtime`) runs one WebAssembly module per call using [Wasmtime](https://wasmtime.dev) and enforces resource limits.

## Execution model

- **Module format:** a core WebAssembly module targeting WASI preview 1 (`wasm32-wasip1`).
- **Entry point:** the module's `_start` export, as produced by a normal `fn main()`.
- **Isolation:** each run gets its own `Store` and its own WASI context. Nothing is shared between runs.
- **Concurrency:** one run uses one core. An agent with `--concurrency N` runs up to N tasks in parallel.

## What a task can see

| Guest path | Host directory | Access |
|---|---|---|
| `/in` | The task's input directory | Read only |
| `/out` | The task's output directory | Read and write |

Everything else is invisible. There is no network, no environment inheritance and no other filesystem access.

The guest receives the `args` from the task as its command line, for example `image-resize /in /out 256`.

## Limits

Every run is bounded by three limits, set per task through the `limits` field.

| Limit | Mechanism | Task field | Default |
|---|---|---|---|
| Memory | Wasmtime `ResourceLimiter` (`StoreLimits`) with `trap_on_grow_failure` | `memory_mb` | 512 MB (CLI `--memory-mb`) |
| CPU budget | Wasmtime fuel | `fuel` | Effectively unlimited (`u64::MAX / 2`) |
| Wall clock | Wasmtime epoch interruption | `timeout_secs` | 300 s (CLI `--timeout-secs`) |
| Disk | The runtime counts the files in `/out` while the task runs | None | 4 GiB, or half of the free disk when that is less, but at least 64 MiB, and 100000 files and folders |

Details:

- **Memory:** growing linear memory past the limit raises a trap, so the run ends instead of the host running out of memory. Other limits per store: 1 instance, 1 memory, 10 tables.
- **Fuel:** Wasmtime consumes fuel as instructions execute. When it reaches zero the run stops with `OutOfFuel`. Fuel is deterministic, which makes it suitable for CPU budgets.
- **Same results everywhere:** relaxed SIMD instructions run in their deterministic form. The bits of a NaN can still differ between processors, because making them equal cost about a third of the speed of the example task.
- **Wall clock:** a background thread advances the engine epoch every 10 ms. At most every 100 ms the running task yields, and the runtime checks the clock and whether the agent was paused or stopped. The same check covers a task that waits in a WASI call, such as a sleep. Past the time limit, the run stops with `TimedOut`. Time spent paused does not count.
- **Disk:** the same check counts the files in `/out`, and they are counted once more when the task ends. Over the limit the task gets `OutOfDisk`.

Killing a module mid-run is safe: the trap unwinds and the store is dropped.

## Outcomes

| Outcome | Meaning | Retried by the server |
|---|---|---|
| `Completed` | `_start` returned, or exited with code 0 | No, the task is done |
| `Exited(code)` | The module called `exit` with a non-zero code | Yes |
| `OutOfFuel` | Fuel budget exhausted | Yes |
| `OutOfDisk` | The task keeps more in `/out` than its disk limit | Yes |
| `TimedOut` | Wall-clock limit exceeded | Yes |
| `Stopped` | The agent was stopped, or [paused](android.md#what-a-pause-does) for more than a minute | Yes |
| `Cancelled` | The task was taken back: cancelled, or its lease was lost | No result is kept |
| `Trapped(message)` | Any other trap, including memory limit and invalid operations | Yes |

A task that fails on all 3 attempts is marked `failed`.

## Measured behaviour

Output of `synapse-bench limits` on the example resize task, on a 12-core Intel Mac:

```text
scenario               wall      fuel used  outcome
default limits        1969ms     3182069155  Completed
fuel 1M                  8ms        1000000  OutOfFuel
timeout 100ms           99ms      136020184  TimedOut
memory 8MB             221ms      477541501  Trapped(... forcing trap when growing memory to 11993088 bytes)
```

Each limit stops the module as designed. The 100 ms timeout fired at 99 ms.

## Module caching

The agent compiles a module once per SHA-256 and reuses it across tasks. Compiled modules live in memory only.

## Choosing a runtime backend

Today every native agent uses Wasmtime with the Cranelift JIT. The [browser worker](browser-worker.md#limits-of-a-task) uses the engine of the browser, with memory and time limits and no fuel. Planned: a `Runtime` trait with a Wasmi interpreter backend for devices without JIT (iOS, very small devices) and a native backend for work that cannot compile to WebAssembly. See [Roadmap](roadmap.md) and [Decisions](decisions.md).

## Platform support

| Platform | Wasmtime tier | Notes |
|---|---|---|
| Linux, macOS, Windows (x86_64) | Mature | Cranelift JIT |
| Linux aarch64 (Raspberry Pi 64-bit) | 2 | Cranelift JIT |
| Android aarch64 | 3 | No CI and no dedicated maintainer in Wasmtime. Runs without signal handlers. The [app](android.md) is tested on an x86_64 emulator |
| iOS | 3 | JIT is not available, interpreter only |

Wasmtime ships frequent security patches. Pin the version and update regularly.

## Known constraints

- A module runs on a single core. Parallelism comes from running many tasks.
- WebAssembly threads are not part of the supported contract.
- wasm32 limits a module to 4 GB of memory.
- Performance is typically 1.3x to 3x slower than native code with Cranelift.
