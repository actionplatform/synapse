# Scheduling and reliability

How Synapse hands out work and recovers when machines fail.

## Pull-based scheduling

Agents ask for work; the server never pushes. An agent worker thread calls `GET /v1/tasks/next` and the server holds the request open (long-poll) until either a task is available or the wait expires (default 25 s, capped at 50 s).

Because each worker pulls only when it is idle:

- Fast machines complete more tasks without any tuning.
- A slow or busy machine is never overloaded.
- Idle agents wake within milliseconds of new work, because the server signals waiting requests when a task becomes ready.

Tasks are claimed in creation order (lowest task id first), skipping those the node cannot run.

## Placement

A node gets a task only when all of these hold:

- The node was started with `--allow-shell`, if the task is a command.
- The node has every label in `runs_on`.
- The memory limit of the task, added to the limits of the tasks the node is already running, fits in the memory the node declared. That is the total memory of the machine, or less with `--memory-mb`.

The limit is reserved in full while the task runs, even if the task uses less. A command without a memory limit reserves nothing.

### Failing at submission

`POST /v1/tasks` answers `422` when the cluster has nodes and none of them, even idle, could run the task. The task is not created. A node counts until 10 minutes after it was last seen.

The task is queued without this check when:

- The cluster has no nodes yet.
- The server loaded the cluster from its database less than 60 seconds ago, because the nodes are still coming back.
- The task sets `wait_for_node`, for nodes that join later.

A queued task waits until a node can run it, or until the [retention time](deployment.md#limits) ends. A large task can wait while smaller ones keep a node busy.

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

An attempt that overruns its lease can still be running when the task is reassigned, so the same task may produce two results. Synapse accepts results only from the agent and attempt that hold the lease:

- A `complete` or an output upload from an attempt that lost its lease returns `409` and is discarded.
- Files left by a failed attempt are deleted before the task is retried.

A task may still run more than once, so write tasks as idempotent.

## Live logs

While a shell or Docker task runs, its agent sends the new output every second, and the server keeps the last 64 KiB of it in memory. The full `output.log` replaces that tail when the task ends.

- Only the agent and attempt that hold the lease can add to the log.
- A retried task starts an empty log.
- If the agent is lost, the tail received so far stays with the failed task. It is not saved to PostgreSQL, so a server restart loses it.
- An agent without live logs works as before: its log appears when the task ends.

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

Agents get `404` on their next poll, register again and continue. What happens to the work depends on where the server keeps its state.

**In memory (default):** queued and running tasks, modules and results are gone, in every cluster. Clients must resubmit.

**In [PostgreSQL](deployment.md#keeping-the-state-in-postgresql):** jobs, modules, inputs and results are loaded back. A task that was running loses its lease, as if the lease had expired:

- It returns to `pending` and its partial outputs are deleted. The interrupted attempt counts towards the 3 attempts.
- If that was the last attempt, it is `failed`.
- A shell command gets a single attempt, so an interrupted one is `failed` and never runs twice.

An agent that was still working on the interrupted attempt gets `403` or `409` and drops its result.

## Failure scenarios

| Scenario | What happens |
|---|---|
| Agent process killed mid-task | Lease expires within 30 s, task is retried on another agent |
| Phone breaks a rule mid-task | The task waits, with heartbeats. After a minute the phone gives it up and the task is retried |
| Browser page closed mid-task | Same as a killed agent. A page that is only hidden finishes its tasks and takes no new ones |
| Agent loses network briefly | Heartbeats fail but the task keeps running. If the network returns before the lease expires, nothing is lost. After expiry the task may run twice, and only the attempt that holds the lease can finish it |
| Task exceeds fuel, memory or time | The sandbox stops it, the agent reports the failure, the task is retried |
| Module that always fails | Fails 3 times, then the task is `failed`. The rest of the job continues |
| Server unreachable from an agent | The agent logs the error and retries; registration retries use exponential backoff from 1 s to 15 s |
| Unknown task or stale attempt | The server answers `404` or `409` and the agent drops the result |

## Not yet handled

- Backoff and jitter between retries
- A distinct "poisoned task" detector (a task that repeatedly kills agents)
- Automatic cancellation of a running task when its lease is lost (the browser worker does it, the native agent does not)
