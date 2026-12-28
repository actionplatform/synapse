# Network analysis: client side

Scope: programs that run on user machines (agent, CLI, runtime, desktop, link, protocol, telemetry, Python SDK). Full findings with code, fix and validation: [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

Evidence words: **proven by code**, **calculated** from constants in the source, **measured** on one busy development machine, **needs a benchmark**.

## Findings

| Id | Severity | Finding | Now | After |
|---|---|---|---|---|
| CLI-004 | P1 | The Python SDK downloads the whole job on each poll, and each finished task makes it poll faster | O(N) bytes and JSON work per poll; up to O(N^2) for a job of N tasks | O(changed tasks) per poll; O(N) for the job |
| CLI-005 | P2 | Each command task builds two more HTTP clients | O(tasks) clients and threads made; O(2 x slots) alive | O(1) clients per agent |
| CLI-011 | P2 | The agent does not know the upload limit of the server | O(file) disk, hash and network for a refused file | O(1): one size check |
| CLI-012 | P2 | Files go one at a time, each with its own round trips | O(n x RTT + bytes / bandwidth) | O(n x RTT / c + bytes / bandwidth) with c transfers at once |
| CLI-013 | P2 | Retries have no jitter, and every slot retries alone | After an outage: nodes x slots requests within one round trip, each 3 s | The same work spread over the delay; one probe per agent |
| CLI-014 | P2 | A heartbeat in trouble can last longer than the lease | Worst case above 100 s per beat | At most one interval per beat |
| CLI-015 | P2 | Transfers and heartbeats share one gRPC connection | Beat latency O(bytes queued / uplink) | Beat latency O(RTT) |
| CLI-020 | P2 | The desktop gateway has no time limits for the server | A request can wait until the system gives up | At most 10 s to connect and 60 s without data |
| CLI-021 | P2 | The CLI polls at a fixed 500 ms and stops at the first error | O(time x N) for a job of N tasks | O(log time) then one request per 5 s, or O(changes) with a long poll |
| CLI-024 | P2 | The SDK opens a connection for each request, and task creation cannot be repeated safely | O(requests) handshakes | O(1) handshakes per thread |
| CLI-027 | P3 | Usage reports go out each 5 s even when nothing changes | O(time) requests per node | O(changes), with a slow keep-alive |
| CLI-028 | P3 | The gRPC channel sends a ping each 10 s when idle | O(time / 10 s) | O(time / 30 s) or longer on battery |
| CLI-029 | P3 | Live logs of all commands wait for each other, and the full log is sent again at the end | O(slots x RTT) per round of parts; 2 x log bytes in the worst case | O(RTT) per round |
| CLI-035 | P3 | The CLI lists all nodes for a check that the server makes too | O(nodes x history); O(tasks) requests | O(1); O(1) requests with events in one answer |
| CLI-043 | P3 | The window asks for the machine state each 2 s, also when it is hidden | O(time) requests, and they can overlap | O(time visible) |
| CLI-047 | P4 | The SDK looks for an existing job before each pure submit | One more round trip per submit | None, when the create call finds the job |

## Traffic of one idle node

| Message | Interval | Per day | Evidence |
|---|---|---|---|
| Usage report (HTTP, signed) | 5 s | 17,280 | proven by code |
| gRPC ping | 10 s | 8,640 | proven by code |
| Long poll for work (HTTP only) | 25 s per slot | 3,456 per slot | proven by code |

## Size of a job answer

Calculated from representative task records, without compression:

| Tasks | Bytes per poll |
|---|---|
| 100 | 26,201 |
| 1,000 | 262,901 |
| 2,000 | 526,901 |

The CLI reads this up to twice per second. The SDK reads it up to 20 times per second while tasks finish. #306 fixes the CLI for jobs, #304 compresses the answers, and neither changes the poll of the SDK (CLI-004).

## Time limits and retries

| Call | Limit | Retry |
|---|---|---|
| Connect | 10 s | - |
| Report (heartbeat, completion) | 10 s | 503: 6 tries, 1 to 5 s apart |
| Transfer | 900 s | 503: 6 tries, 1 to 5 s apart |
| Poll for work | long poll of 25 s and a margin | each 3 s, per slot |
| Register | - | 1, 2, 4, 8, 15 s |
| Results and outputs (`insist`) | a total deadline | each 3 s |
| Desktop gateway | none (CLI-020) | none |
| Python SDK | set by the caller | 503 for all calls, connection errors for GET; 6 tries (see CLI-024 for #307) |

No retry has jitter (CLI-013). A heartbeat in trouble can last more than 100 s, longer than lease and grace together (CLI-014).

## Good points to keep

- HTTP clients keep connections open, and `TCP_NODELAY` is on by default on the client and since #281 on the server.
- When gRPC fails, the agent goes back to HTTP.
- Project files travel in batches of up to 16 MiB.
- The other polls of the dashboard stop when the page is hidden, and wait for the last answer.

## Open pull requests

| Pull request | Effect here | What stays open |
|---|---|---|
| #304 | smaller bodies | bodies are still whole in memory; the desktop should declare its gzip feature |
| #306 | small job answers for the CLI | SDK, workflow and install waits, fixed interval, end at the first error |
| #307 | one connection for many SDK requests | bring back the retry for 503; send a `request_key` |

## Order of work

1. Compact polls in the SDK, with a delay that does not go back (CLI-004).
2. Keep the retry for 503 in #307 (CLI-024).
3. Jitter and one shared state per agent (CLI-013), then one deadline per heartbeat (CLI-014).
4. Time limits in the gateway (CLI-020).
5. Backoff and patience in the CLI waits (CLI-021).
6. Several transfers at once (CLI-012).

## Benchmarks that are missing

- 1,000 files of 10 KB with 50 ms of latency, with 1, 4 and 8 transfers at once.
- Latency of heartbeats during an upload of 64 MiB at 1 Mbit/s.
- Restart of a server with 100 agents: requests per 100 ms.
