# Validation plan

A finding is closed when its test passes and the measurement before and after is written in the pull request. A pull request that claims a gain without a number says "not measured".

## Rules

1. Measure the base first, on the commit before the change.
2. Use a release build, a quiet machine and at least ten runs. Give the median, the minimum and the maximum.
3. Write down processor, memory, system, database, network delay and commit.
4. Change one thing at a time.
5. Run load tests on a private server, never on the hosted one.
6. When the difference is smaller than the spread, the result is "no difference shown".

## Correctness before speed

| Area | Must hold after each change | Where |
|---|---|---|
| Totals kept with the state | Equal to a full walk, in debug builds | Server tests, #297 |
| Order of claims | Same tasks to the same nodes as before, unless the change is about order | Server tests |
| Durability | An accepted answer survives a restart | `server/tests/persistence.rs` |
| Retries | No task is given twice inside a lease | `server/tests/retries.rs` |
| Compatibility | An old agent with a new server, and the reverse | End-to-end tests |
| Sandbox | Limits of time, fuel and memory still stop a task | Runtime tests |

## Checks by phase

| Phase | Check | Passes when |
|---|---|---|
| 1 | SIGTERM during a long command | The folder is gone, the child ended, and the task is back in the queue before the lease ends |
| 1 | Container task that makes folders, as a normal user on Linux | Nothing stays, or the agent reports what stays |
| 1 | Command that prints 100 MiB | The task succeeds, the log has a note, and memory stays under the chosen limit |
| 1 | SDK map of 2,000 tasks against a counting fake server | Bytes grow with the tasks, not with tasks x polls |
| 2 | Claims with 100 pending and 2,000 finished tasks | The time does not change with the number of finished tasks |
| 2 | Batch of 256 changes at 1 ms delay | Round trips follow the statements / 64, not the statements x 2 |
| 2 | Request of an application with 10 and 20,000 clusters | Same time inside the spread |
| 2 | Stopped database | The readiness check fails, and the age of the journal grows in the metrics |
| 3 | Idle release agent for 10 minutes | Fewer wake-ups and processes than the base |
| 3 | Full storage under a memory limit, then a restart | The process is not killed |
| 4 | 50 waiting nodes, one new task | Claims that return nothing do not grow with the nodes |
| 4 | Restart of the server with a running task | The attempt finishes once |
| 5 | One cluster under full load, heartbeat of another | p99 of the heartbeat stays near its idle value |
| 5 | Take-over between two servers | No task is given twice |

## Load test

| Level | Nodes | Clusters | Retained tasks | Purpose |
|---|---|---|---|---|
| A | 50 | 1 | 2,000 | Limits of one cluster |
| B | 1,000 | 1,000 | 20,000 | Many small clusters |
| C | 2,000 | 40 | 50,000 | Limits of the server |

For each level, record p50, p95 and p99 of the heartbeat, the claim and the completion, processor time, resident memory, the lock wait, the commit time and the refused requests. The goals are set after level A gives the first numbers, because none exists today. Simulated nodes have to be written first.

## Watch for regressions

- Keep the JSON output of the benchmarks for each release and compare it with the one before.
- Track the size of the image and of the CLI archives, and the duration of CI jobs.
- Compare on the same kind of machine only.

## After the fixes

Update the state of each id in [findings.md](findings.md), add the numbers to [benchmarks.md](benchmarks.md), and give the scores again.
