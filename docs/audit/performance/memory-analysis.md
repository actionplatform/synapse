# Memory analysis: client side

Scope: programs that run on user machines (agent, CLI, runtime, desktop, link, protocol, telemetry, Python SDK). Full findings with code, fix and validation: [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

Evidence words: **proven by code**, **calculated** from constants in the source, **measured** on one busy development machine, **needs a benchmark**.

## Findings

| Id | Severity | Finding | Now | After |
|---|---|---|---|---|
| CLI-003 | P1 | The log of a command has no limit and is read whole into memory, twice | Memory O(2 x log size) per slot; disk O(log size) | Memory O(part size), 256 KiB on the stream; disk O(cap) |
| CLI-010 | P2 | Transfers hold and copy whole files | Memory O(2 x file) per slot, plus growth copies on receive | Memory O(file) with `Bytes`; O(part) with streams |
| CLI-023 | P2 | The SDK keeps the outputs of up to 1,024 results, and all inputs while a map runs | O(1,024 x outputs) kept; O(all inputs) in `map` until the tasks end | O(byte limit) kept; O(inputs being sent) in `map` |
| CLI-026 | P2 | Slots take tasks without a look at free memory | Memory O(slots x task memory) | Memory O(free memory) |
| CLI-041 | P3 | `as_completed` downloads every output before it gives the first | Time to first result O(ready x output) | O(one output) |

## What holds memory

| Holder | Limit today | Evidence |
|---|---|---|
| Command log during upload | none in the agent; 2 x log size | proven by code |
| Artifact during upload | 1 GiB per file, one or two copies, per slot | proven by code |
| gRPC receive window | 4 MiB per stream and per connection | proven by code |
| Batch of project files | 16 MiB | proven by code |
| Live log tail | 64 KiB per command | proven by code |
| Compiled modules | 16 modules of any size | proven by code |
| WebAssembly memory | limit of the task, per slot | proven by code |
| Results in the SDK | 1,024 futures of any size | proven by code |
| Queue of error reports | 30 reports | proven by code |

## Idle footprint

An idle debug build of an earlier version had about 4.5 MB resident and 16 threads (measured). The system may have moved unused pages out, so a fresh release build needs its own measurement. The desktop adds a webview, which was not measured.

## Worst case of one node

The agent takes one task per core. With 12 slots, each sending a log of 64 MiB (the default limit of the server), the log buffers alone can use 12 x 2 x 64 MiB = 1.5 GiB (calculated). Logs above that limit use more, and then fail.

## Good points to keep

- Live logs send a tail with a limit, and a slow server cannot make a queue grow.
- Transfers on gRPC use parts of 256 KiB, so the send side does not copy the body again (#284).
- Queues between threads have limits, or carry only small signals.

## Order of work

1. Limit the command log (CLI-003).
2. Merge #303 and share its sample (CLI-026).
3. Use `Bytes` in the transfer interfaces (CLI-010), then streams from files.
4. Limit the results of the SDK by bytes (CLI-023).

## Benchmarks that are missing

- Peak resident memory for artifacts and logs of 16, 64 and 256 MiB, with 1 and 12 slots.
- `tracemalloc` of a map with 1,000 inputs of 1 MB.
- Resident size of 16 compiled modules of 1, 10 and 50 MB.
