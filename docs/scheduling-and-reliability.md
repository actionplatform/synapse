# Scheduling and reliability

How Synapse hands out work and recovers when machines fail.

## Pull-based scheduling

Agents ask for work; the server never pushes. An agent worker thread calls `GET /v1/tasks/next` and the server holds the request open (long-poll) until either a task is available or the wait expires (default 25 s, capped at 50 s).

Because each worker pulls only when it is idle:

- Fast machines complete more tasks without any tuning.
- A slow or busy machine is never overloaded.
- Idle agents wake within milliseconds of new work, because the server signals waiting requests when a task becomes ready.

Tasks are claimed in creation order (lowest task id first).

## Leases

Claiming a task creates a **lease** lasting 30 seconds, bound to the agent and the attempt number.

- The agent renews the lease with a heartbeat every 10 seconds while the task runs.
- If the lease expires, a background reaper (running every second) releases the task.
- A heartbeat for a lease that is no longer valid returns `409`.

This is how a machine that crashes, loses power or drops off the network gets its work reassigned, without the server having to detect the failure any other way.

## Attempts and retries

Each claim increments the task's attempt counter. A task gets at most **3 attempts**.

| Event | Result |
|---|---|
| Agent reports `completed: true` | Task is `done` |
| Agent reports a failure and attempts < 3 | Task returns to `pending` |
| Agent reports a failure and attempts = 3 | Task is `failed` |
| Lease expires and attempts < 3 | Task returns to `pending` |
| Lease expires and attempts = 3 | Task is `failed` |

A failed task keeps the last outcome message so you can see why. There is currently no backoff or jitter between attempts. A retried task is simply eligible again immediately. See the [Roadmap](roadmap.md).

## Deduplication

An attempt that overruns its lease can still be running when the task is reassigned, so the same task may produce two results. Synapse accepts the **first** `complete` with `completed: true` and discards the rest:

- A later `complete` for a task that is already `done` returns `409` and is logged as a duplicate.
- Output uploads for a `done` task are rejected with `409`.

Output files are keyed by name, so tasks should write the same names deterministically. If two attempts both upload before the first completion lands, the files they write have the same names and should have the same content for a deterministic task. Write tasks as idempotent.

## Node states

`GET /v1/nodes` derives a state from how recently the agent was seen (any poll or heartbeat counts):

| State | Condition |
|---|---|
| `online` | Seen within the last 15 seconds, not running a task |
| `busy` | Online and holding at least one lease |
| `unknown` | Seen between 15 and 30 seconds ago |
| `lost` | Not seen for more than 30 seconds and still holding a task. Without one, the node is removed from the list |

Node state is informational today. Reassignment is driven by lease expiry, not by node state. A node marked `unknown` keeps its tasks until the lease runs out.

A long-polling idle agent refreshes its last-seen time on every poll, so a healthy idle agent stays `online`.

## Server restarts

State lives in memory. After a restart:

- Queued and running tasks, modules and results are gone.
- Agents get `404` on their next poll, register again and continue.
- Clients must resubmit.

Persistent state is [planned](roadmap.md).

## Failure scenarios

| Scenario | What happens |
|---|---|
| Agent process killed mid-task | Lease expires within 30 s, task is retried on another agent |
| Agent loses network briefly | Heartbeats fail but the task keeps running. If the network returns before the lease expires, nothing is lost. After expiry the task may run twice, and the first result wins |
| Task exceeds fuel, memory or time | The sandbox stops it, the agent reports the failure, the task is retried |
| Module that always fails | Fails 3 times, then the task is `failed`. The rest of the job continues |
| Server unreachable from an agent | The agent logs the error and retries; registration retries use exponential backoff from 1 s to 15 s |
| Unknown task or stale attempt | The server answers `404` or `409` and the agent drops the result |

## Not yet handled

- Backoff and jitter between retries
- A distinct "poisoned task" detector (a task that repeatedly kills agents)
- Capacity-aware placement (the server does not yet match task limits against a node's declared memory)
- Automatic cancellation of a running task when its lease is lost
