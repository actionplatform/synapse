# CPU analysis: client side

Scope: programs that run on user machines (agent, CLI, runtime, desktop, link, protocol, telemetry, Python SDK). Full findings with code, fix and validation: [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

Evidence words: **proven by code**, **calculated** from constants in the source, **measured** on one busy development machine, **needs a benchmark**.

## Findings

| Id | Severity | Finding | Now | After |
|---|---|---|---|---|
| CLI-006 | P2 | An idle agent wakes about 121 times per second | O(time) wake-ups, idle or not | O(events); the ticker costs only while a WebAssembly task runs |
| CLI-007 | P2 | The agent starts helper programs all day, also when idle | O(time / interval) process starts | O(changes), or a few starts per hour |
| CLI-008 | P2 | Registration waits for Docker and for a tool scan in sequence | O(sum of tool times); worst case 20 + 13 x 15 = 215 s | O(1) before the first registration; scan O(slowest tool) |
| CLI-009 | P2 | The processor limit on Unix reads every process each 200 ms for each command | O(C x (P + T)) per 200 ms for C paced commands, P processes and T threads | O(P) per 200 ms with one shared scan; O(1) with a cgroup |
| CLI-019 | P2 | The desktop gateway takes the session lock on async threads while slow work holds it | Request wait O(time of the change) | O(1) |
| CLI-025 | P2 | Slots compile the same module at the same time | O(slots) downloads and compiles for the first tasks of a job | O(1) |
| CLI-032 | P3 | WebAssembly runs with both fuel and epoch checks | O(blocks) checks of two kinds | O(blocks) checks of one kind |
| CLI-039 | P3 | No release profile for the binaries that users download | Not applicable | Not applicable |
| CLI-040 | P3 | The bench measures one image task, once | Not applicable | Not applicable |
| CLI-042 | P3 | Error reports start a thread and an HTTP client in each short CLI command | O(1) per command, always | O(1) only after the first event |
| CLI-044 | P4 | The cluster id and public key are computed for each request | O(1) hash and encoding per request | O(1) read |
| CLI-046 | P4 | Each WebAssembly task makes its own memory mapping | One map and unmap per task | One reset per task |
| CLI-050 | P4 | Each running command is checked each 100 ms | O(time) per command | O(events) |

## Idle work

| Source | Interval | Wake-ups or starts | Evidence |
|---|---|---|---|
| Epoch ticker of the runtime | 10 ms | 100 per second | proven by code |
| Wait for the end (`leave_at_the_end`) | 100 ms | 10 per second | proven by code |
| Label watcher (`rest`) | 100 ms | 10 per second | proven by code |
| Pause watcher | 1 s | 1 per second | proven by code |
| `pmset` (macOS) | 5 s | 17,280 per day | proven by code |
| `docker version` | 15 s | 5,760 per day | proven by code |
| Tool scan, 13 tools | 600 s | 144 scans per day | proven by code |

An idle debug build of an earlier version used 462.7 s of processor time in about 47 h, about 0.27% of one core, with about 18 idle wake-ups per second as the system counts them (measured). So the average load is small. The problem is the number of wake-ups on machines with a battery.

## Helper programs

Measured with load on the machine. The first two rows are 20 runs, the others one run.

| Program | Time |
|---|---|
| `pmset` | median 14.2 ms, maximum 19.3 ms |
| `docker version` | median 29.0 ms, maximum 93.8 ms |
| `mvn --version` | 1,825 ms |
| `php --version` | 328 ms |
| `java --version` | 239 ms |
| `ruby --version` | 144 ms |
| `python3 --version` | 123 ms |
| `go version` | 117 ms |
| `gcc --version` | 105 ms |
| `cmake --version` | 78 ms |
| `cargo --version` | 45 ms |
| `git --version` | 44 ms |
| `node --version` | 41 ms |
| `make --version` | 23 ms |

The sum of the tool scan is about 3.1 s, because the tools are asked in sequence before the first registration (CLI-008).

## Busy paths

- No busy wait was found. All loops sleep or wait on a channel.
- The poll of the server for work is a long poll of 25 s, or a gRPC stream. This is good.
- The processor limit on Unix is the only loop whose cost grows with the number of processes of the system (CLI-009).
- The CLI and the SDK parse the full job on each poll. The network part is in [network-analysis.md](network-analysis.md).
- The locks of the agent are held for short times. The exception is the session lock of the desktop (CLI-019).

## Order of work

1. Merge #283 (CLI-025).
2. Separate the address of the gateway from the session lock (CLI-019).
3. Register before the tool scan (CLI-008).
4. Replace sleeps with a condition, start the ticker on demand, and read the battery less often (CLI-006, CLI-007).
5. Share the process sample (CLI-009).

## Benchmarks that are missing

- Idle release agent for 10 minutes: wake-ups and processor time.
- Paced commands on Linux: 1, 4 and 8 at once.
- Fuel and epoch checks: one, the other, both.
- Release profile: size and speed.
