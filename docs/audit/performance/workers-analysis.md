# Queue, jobs and workers analysis

Commit read: `3cd5854`. Nothing was measured: each statement below is proven by code unless it says *needs benchmark*. Ids point to [findings.md](findings.md). This file covers the server side of the queue and the browser worker, not the agent program.

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

## Summary

- The queue is the ordered map of all tasks of a cluster. Nodes pull work with a long poll or a gRPC stream, and hold it with a lease of 30 s that a heartbeat renews every 10 s.
- The model is sound: attempts have ids, late results are refused, retries wait longer each time, and lost work returns to the queue.
- The cost of a claim grows with the history (SRV-004), and with the tasks that no node can take (SRV-011). Idle nodes cost work each second (SRV-010).

## Life of a task

| State | Enters | Leaves |
|---|---|---|
| Staging | Submission with inputs that are still missing | `ready`, cancel, or age |
| Pending | Submission, `ready`, retry, lost node | Claim, cancel |
| Leased | Claim | Completion, failure, lost lease, cancel |
| Done | Accepted result | Retention |
| Failed | No attempts left, quarantine, cancel | `release` for quarantine, retention |

## Scheduling

| Aspect | Now | Finding |
|---|---|---|
| Order | By id of the task, oldest first | SRV-030 |
| Search | Over all retained tasks | SRV-004 |
| Matching | Shell, container, features, labels, tools, taints, resources, power | SRV-011 |
| Better node | A node leaves a task for a freer node for a short time | SRV-011 |
| Priority | None | SRV-030 |
| Fairness between jobs | None | SRV-030 |
| Limits of an application | Running tasks and CPU per day | SRV-004 |
| Wake-up | All waiting nodes for each event | SRV-009 |

A task that nobody can take does not block the others: the search goes past it, at a cost.

## Leases, losses and retries

| Case | Behaviour | Time to recover | Finding |
|---|---|---|---|
| The node dies | The lease and the grace end, the task returns | 60 s, plus up to 1 s of the reaper | none |
| The node leaves in order | The task returns at once | The retry delay, about 2 s | none |
| The answer of a claim is lost | As a dead node, and it counts as a loss | 60 s | SRV-028 |
| The server restarts | Each running task counts a loss and starts again | One claim | SRV-029 |
| The task fails | Retry after 2 s, doubled each time, at most 60 s, with a random part | By the delay | none |
| Three losses, or the retry budget when it is larger | Quarantine, until a person releases it | Manual | none |
| Completion sent twice | The second gets a conflict | none | SRV-044 |

Orphans: a leased task always has an expiry, so none stays leased for ever. The search for expired leases visits all tasks each second (SRV-003).

## Workflows

- A completion advances every open workflow of the cluster (SRV-019).
- When the next stage has no room, its full preparation is repeated each second until there is room or the workflow passes the retention (SRV-018).
- Each shard carries its own copy of the variables (SRV-020).
- A workflow finishes in the server, so it does not need the client that sent it.

## Growth

| Data | Limit | Released by |
|---|---|---|
| Tasks | 2,000 by cluster, 50,000 by server | Retention of 24 h, or earlier for room |
| Jobs | 100 by cluster | Same |
| Files | 256 MiB by cluster, 1 GiB by server | With the job, or when unused |
| Events of a task | 32 | The oldest leaves |
| Log in memory | 64 KiB by task | The oldest bytes leave |
| Nodes in memory | 50 by cluster, 2,000 by server | 10 minutes of silence, 1 hour when paused |
| Samples of usage | 60 by node | The oldest leaves |
| Log readers with a long poll | 64 by cluster | End of the request |
| Changes waiting for the database | No metric of the depth | The writer (SRV-014) |

## Capacity model

With N idle slots and T retained tasks, the server examines about N x T tasks per second with no work to do, because each slot claims once per second and each claim visits all tasks. With the default limits of one cluster (50 nodes, 2,000 tasks) and one slot per node, that is 100,000 visits per second, plus those of the load and of the application limits. This is arithmetic from the code, not a measurement, and the time of a visit *needs benchmark*. After #312 the visits follow the open tasks. After SRV-010 they follow the events.

## Browser worker

- The number of slots and a cache of four modules bound the memory.
- Modules and inputs are fetched one after the other, and hashes run in JavaScript on the page (SRV-049).
- The page is sent whole at each visit (SRV-046).

## Work outside requests

| Work | Interval | Cost | Finding |
|---|---|---|---|
| Reaper | 1 s | O(all tasks of the server), under the lock | SRV-003 |
| Rates, sign-in attempts and nonces | 1 s | O(entries) | SRV-048 |
| Writer | For each batch | One transaction | SRV-006, SRV-033 |

When the writer or the reaper ends, the server ends, so a broken server does not go on in silence.

## Order of work

1. Merge #297 and #312.
2. An index of leases by expiry (SRV-003) and of pending tasks by need (SRV-011).
3. Wakes that match the work (SRV-009), then no more polling (SRV-010).
4. Confirm assignments and leases after a restart (SRV-028, SRV-029).
5. Turns between jobs (SRV-030).

## What to measure

- Time from `ready` to the start of the task, at p50, p95 and p99.
- Claims per second, and claims that return nothing.
- CPU of the server with 0, 50 and 2,000 idle nodes.
- Tasks repeated by each restart of the server.
