# Scheduling and reliability

How Synapse hands out work and recovers when machines fail.

## Pull-based scheduling

Agents ask for work; the server never pushes. An agent worker thread calls `GET /v1/tasks/next` and the server holds the request open (long-poll) until either a task is available or the wait expires (default 25 s, capped at 50 s).

Because each worker pulls only when it is idle:

- Fast machines complete more tasks without any tuning.
- A slow or busy machine is never overloaded.
- Idle agents wake within milliseconds of new work, because the server signals waiting requests when a task becomes ready.

Jobs take turns: each time a node takes a task, it takes the oldest one of the job that has waited for its turn the longest, and skips what it cannot run. A small job does not wait for a large one that came before it. The tasks of one job are taken in creation order (lowest task id first), and each stage of a workflow is a job. After a restart of the server the turns start again with the oldest task.

## Placement

A node gets a task only when all of these hold:

- The node runs commands, if the task is a command. Browser nodes do not, and Android nodes do only with their companion app. A node started with `--containers-only` takes only commands with an `image`.
- The node has every [tool](workflows.md#tools) in `requires`, and every feature the task needs, such as `files` for a [project](protocol-api.md#files-and-projects) or `cache`.
- The node is not [drained](cli-reference.md#synapse-drain-key), and its [limits](#limits-of-a-node) leave room for the task.
- The node has every label in `runs_on` and none in `avoid`. `node:<name>` is a label of the node with that name.
- The task tolerates every [taint](workflows.md#nodes-that-refuse-jobs) of the node. The taint `on-battery`, and `avoid: on-battery`, count only while the machine is on its battery.
- The memory limit of the task, added to the limits of the tasks the node is already running, fits in the memory the node declared. That is the total memory of the machine, or less with `--memory-mb`.
- The CPUs in `cpu_millis`, added to those of the tasks the node is already running, fit in the CPUs of the machine.
- The disk in `disk_mb`, added to that of the tasks the node is already running, fits in the free disk of the last report of the node. A node that reports no disk does not get such a task.

Memory and CPUs are reserved in full while the task runs, even if the task uses less. A command without them reserves nothing. The CPUs are only a reservation: a task that uses more is held back only by the [limits](#limits-of-a-node) of the node.

A node also [reports](protocol-api.md#post-v1agentsusageagent_idid) the memory and CPU its machine is using, with other programs included. When the last report shows less free than the task asks for, and another idle node has enough, the task is left to that node. After 30 seconds without being taken it goes to any node where the reservation fits, so a task never waits forever for a calm machine.

A command that reserves neither memory nor CPUs says nothing about what it needs. A node that already runs a task, and whose last report shows 95% of the CPU or 85% of the memory in use, takes only one such command every 30 seconds. An idle node always takes one. Reserve resources for heavy commands, so that the right number of them runs at once.

An agent also looks at the free memory of its machine before a slot asks for a task, so fewer tasks than `--concurrency` may run at once:

- 15% of the memory stays free.
- A slot that asks, and a command that started less than 30 seconds ago, count as an eighth of the memory, up to 1 GB, or as what the command reserved. After that only what the machine really uses counts.
- An agent that runs nothing always asks for one task.

Reserve memory for the commands that need more than that. Nothing stops a command that grows later.

### Limits of a node

The owner of the cluster sets them for each machine on the **Nodes** page, or with [`PUT /v1/nodes/{key}/limits`](protocol-api.md#put-v1nodeskeylimits). They belong to the key of the node and stay when it leaves, joins again or changes its key on the same device while it is in the list. A revoked machine that joins with a new key starts without limits.

| Limit | New tasks | Running tasks |
|---|---|---|
| Processors | The CPU requests add up to no more than the limit, and so many tasks run at once as the limit has cores, rounded up | Capped, see below |
| Memory | The memory limits of the tasks add up to no more than the limit | Not changed. A module and a container can never use more than the memory of their own task. A shell command can, because nothing caps its memory |
| Hours | None outside the hours | They finish |

The agent learns a change with its next report, within 5 seconds, or 15 seconds on a phone or a node that runs nothing. It splits the processors evenly between its running tasks and caps each one:

| Task | Cap |
|---|---|
| Container | Hard, by Docker. `docker update` changes a running one |
| Shell command on Windows | Hard, by the job object that holds its processes |
| Shell command on Linux and macOS | On average over a few seconds. These systems give a program without privileges no hard cap, so the agent stops the processes of the command for a moment when they are ahead of their share. A command that starts many very short programs, or that moves a process to another group, can use more |
| WebAssembly module | On average. A module uses one core at most, and the agent makes it rest between slices of 100 ms |

Time spent waiting counts for the time limit of a task, so a strict limit may need longer time limits. The agent itself, the transfer of files and the compilation of modules are not capped.

An agent older than 0.14.0 and the browser worker do not cap running tasks. The server still limits their new tasks.

The hours are kept in UTC. The **Nodes** page shows them in the time zone of the browser, so they move by one hour when daylight saving time starts or ends.

### Failing at submission

`POST /v1/tasks` answers `422` when the cluster has nodes and none of them, even idle and plugged in, could run the task. The task is not created. A node counts until 10 minutes after it was last seen.

The task is queued without this check when:

- The cluster has no nodes yet.
- The server loaded the cluster from its database less than 60 seconds ago, because the nodes are still coming back.
- The task sets `wait_for_node`, for nodes that join later.

A drained node still counts here, because it can come back.

A queued task waits until a node can run it, or until the [retention time](deployment.md#limits) ends. A large task can wait while smaller ones keep a node busy.

## Leases

Claiming a task creates a **lease** lasting 30 seconds, bound to the agent and the attempt number.

- The agent renews the lease with a heartbeat every 10 seconds while the task runs.
- If the lease expires, the node keeps the task for a **grace window** of 30 more seconds. A heartbeat or a result that arrives in the window counts, and the task goes on as if nothing had happened.
- After the window the node is lost, and a background reaper (running every second) releases the task.
- A heartbeat for a task that was released returns `409`.
- An assignment that does not reach its agent is given back at once when the connection ends before the answer leaves. Over gRPC, an agent that opens a new stream names the attempts it runs: one that it does not name and never spoke of in 20 seconds is given back too. Such an attempt counts neither as an attempt nor as a lost node.
- During the grace window the task is still `running`, and its `outcome` says that the node is silent.

Commands run with a lower priority than their agent, so a busy machine still sends the heartbeats. When Linux runs out of memory it ends a command before the agent.

A machine that loses Wi-Fi for less than about a minute does not cause duplicate work. The cost is that work from a dead machine waits 60 seconds. Change the window with [`--grace-secs`](deployment.md#limits).

This is how a machine that crashes, loses power or drops off the network gets its work reassigned, without the server having to detect the failure any other way.

## Attempts and retries

Each claim increments the task's attempt counter. A task that fails runs again until its attempts are used. How many it gets depends on `retries`:

| Task | Without `retries` | With `retries: n` |
|---|---|---|
| WebAssembly module | 3 attempts | 1 + n attempts |
| Shell or Docker command | 1 attempt, so a failure is not repeated unless you ask | 1 + n attempts |

Set it with `retries` in a [workflow](workflows.md), `--retries` in `synapse run` and `synapse submit`, or the `retries` field of [`POST /v1/tasks`](protocol-api.md#post-v1tasks). The most is 10.

| Event | Result |
|---|---|
| Agent reports `completed: true` | Task is `done` |
| Agent reports a failure, and attempts are left | Task returns to `pending` and waits before the next attempt |
| Agent reports a failure on the last attempt | Task is `failed`, in quarantine |
| Node is lost or revoked | Task returns to `pending` for another node. See [Lost nodes](#lost-nodes) |

A command without `retries` that fails is not repeated and does not go to quarantine. The output of a failed attempt is deleted when the task runs again. A failed task keeps the last outcome message so you can see why.

### Lost nodes

A task whose node crashed, went silent, left, joined again or was revoked goes back to the queue for another node, with or without `retries`. A restart of the server alone does not do this: see [Server restarts](#server-restarts). The interrupted attempt does not use one of the attempts of the task, and a workflow stage goes on until its tasks end.

**A command may therefore run again after its node was lost**, even without `retries`. The first run may have done part of its work, and for a short time both may be running. Write commands that can be repeated, such as a deploy that checks what is already there.

A task that loses 3 nodes goes to [quarantine](#quarantine), so a task that takes machines down cannot go on forever. With 3 or more `retries` the limit is 1 + `retries`. The count survives a restart of the server.

### Wait between attempts

After a failure the task is not offered to any node for a while. The wait starts at 2 seconds, doubles on each failure up to 60 seconds, and a random part of its second half is taken, so tasks that failed together do not come back together. With the default values the second attempt starts 1 to 2 seconds after the first failure, and the third 2 to 4 seconds after the second. Other tasks run in the meantime. `retry_in_secs` in [`GET /v1/jobs/{id}`](protocol-api.md#get-v1jobsid) shows the time left, and `--retry-delay-secs` changes the first wait.

### Quarantine

A task that used all its attempts, or that [lost too many nodes](#lost-nodes), is set aside:

- Its status is `failed`, with `quarantined` set to `true`. No node gets it again.
- It keeps its inputs and its module, so it can run again without being sent again.
- `synapse release <task id>` queues it once more, with a new set of attempts. Attempt numbers continue from where they stopped.

It is deleted with its job, like any finished task.

## Deduplication

An attempt that overruns its lease can still be running when the task is reassigned, so the same task may produce two results. Synapse accepts results only from the agent and attempt that hold the lease:

- A `complete` or an output upload from an attempt that lost its lease returns `409` and is discarded.
- Files left by a failed attempt are deleted before the task is retried.

A task may still run more than once, so write tasks as idempotent.

## Live logs

While a shell or Docker task runs, its agent sends the new output every second, and the server keeps the last 64 KiB of it in memory. The full `output.log` replaces that tail when the task ends. Of a log above 16 MiB the agent sends the start and the end, with a note of what it left out: write long output to a file and return it as an artifact. The positions of a cut log start again with it, so read it from its end. A reader can [wait for new output](protocol-api.md#get-v1historyjobtasksidlog) in place of asking again and again.

- Only the agent and attempt that hold the lease can add to the log.
- A retried task starts an empty log.
- If the node is lost, the tail received so far is dropped when the task goes back to the queue. The tail is not saved, so a server restart loses it.
- An agent without live logs works as before: its log appears when the task ends.

## Validating results

A node can return a wrong result, through a hardware fault or on purpose. A task sent with `validate` (`synapse submit --validate`) is final only when two nodes return the same result:

1. The first node runs the task. The server keeps a digest of the names and contents of its output files, deletes the files and queues the task again.
2. Another node runs it. If both digests are equal the task is `done`, with the files of the second node.
3. If they differ, a third node decides. The two equal results win, and the other node is marked as wrong.
4. Three different results put the task in [quarantine](#quarantine). Nobody is marked, because the module itself is probably not deterministic.

The runs happen one after the other, never twice on the same node key. No node is told that its work is being compared. A failed attempt is not a result and follows the usual [retries](#attempts-and-retries).

### Reputation and spot checks

Comparing everything doubles the work, so the server keeps a record for each pair of node key and module hash:

| Record of the node | What happens to its first result |
|---|---|
| Fewer than 10 results confirmed in a row | Always compared |
| `n` results confirmed in a row, 10 or more | Compared with probability `1/n`, chosen at random after the result arrives. Otherwise it is final |
| One wrong result | The record goes back to zero |

Only compared results count. `synapse nodes` shows the wrong results of each node in the `WRONG` column, and [`GET /v1/nodes`](protocol-api.md#get-v1nodes) has the record for each module. The record is deleted with its module, when no task has used it for the [retention time](deployment.md#limits) or the cluster runs out of space. A new version of a module has a new hash and starts from zero.

### Rules

- Only WebAssembly tasks can be validated.
- Two different nodes must be able to run the task, or it is refused with `422`. With only two nodes a difference cannot be decided: after 60 seconds without a third node the task goes to quarantine.
- The module must be [deterministic](writing-tasks.md#deterministic-results).
- Revoking a node deletes its record, and its result in tasks that are not finished. Results already accepted stay.

Validation does not stop nodes that agree to return the same wrong result, or one person who enrolls several keys. See [Security](security.md#wrong-results).

## Node states

`GET /v1/nodes` derives a state from how recently the agent was seen (any poll or heartbeat counts):

| State | Condition |
|---|---|
| `online` | Seen within the last 15 seconds, not running a task |
| `busy` | Online and holding at least one lease |
| `unknown` | Not seen for more than 15 seconds. It keeps its tasks while the lease and the grace window last |
| `paused` | The [Android agent](android.md#what-a-pause-does) reported that a rule of its owner stops it. It gets no task until it asks for one |
| `lost` | Not seen for longer than the lease and the grace window together, 60 seconds by default |

A node that holds no task is removed from the list 30 seconds after it was last seen, or one hour if it is `paused`.

An idle agent counts as seen while its long poll is open, so a healthy idle agent stays `online`.

## Server restarts

A server that is told to stop (`SIGTERM`, as `docker stop` sends) accepts no new connection, gives no new task, answers the requests that wait and saves its last changes. This takes at most about 5 seconds.

After a restart, an agent without a running task gets `404` on its next poll, registers again and continues. What happens to the work depends on where the server keeps its state.

**In memory (`--state memory`, and the container image by default):** queued and running tasks, modules and results are gone, in every cluster. Clients must resubmit.

**In [SQLite (default) or PostgreSQL](deployment.md#where-the-state-is-kept):** jobs, modules, inputs and results are loaded back. A task that was running keeps its attempt, its node and the outputs it already sent:

- The lease starts again when the server is back. The node has the lease and the grace window, 60 seconds by default, to send a heartbeat or the result. The task then ends as if nothing had happened, and no loss is counted.
- A node that does not come back in that time, or that registers again because its agent restarted too, is a [lost node](#lost-nodes).
- A task that a server older than this rule left running returns to `pending` and counts a lost node.
- The tasks of a job that ended stay in the database, so the start does not wait for the whole history. The server reads them when somebody asks for the job, and drops them from memory again after 5 minutes without a request. A server that goes on does the same with the jobs that end. A job with a quarantined task, or of a workflow that goes on, is loaded.
- Modules, inputs and outputs above 64 KiB stay in the database. The server reads one from there when a client or a node asks for it, so its start does not wait for every file. Logs, and the files that a workflow still has to pass on, are loaded.

Workflows continue from the stage where they were. Quarantined tasks, the waits of tasks that failed, results that wait for confirmation and the reputation of nodes continue as they were.

An agent that was still working on an attempt that the server took back gets `403` or `409` on its next heartbeat, stops the task and drops its result.

## Failure scenarios

| Scenario | What happens |
|---|---|
| Agent stopped from an app | The agent leaves the cluster and its tasks go back to the queue at once |
| Agent process killed mid-task | The task is retried on another agent after the lease and the grace window, about 60 s |
| Node revoked mid-task | The task goes to another node at once. The revoked machine stops it on its next heartbeat, within about 10 s |
| Phone breaks a rule mid-task | The task waits, with heartbeats. After a minute the phone gives it up and the task is retried |
| Browser page closed mid-task | The page leaves the cluster and the task goes to another node at once. A page that is only hidden finishes its tasks and takes no new ones |
| Agent loses network briefly | Heartbeats fail but the task keeps running, and the native agent repeats an upload or a result that did not arrive. If the network returns before the grace window ends, nothing is lost. After that the task may run twice, and only the attempt that holds the lease can finish it |
| Task exceeds fuel, memory or time | The sandbox stops it, the agent reports the failure, the task is retried |
| Module that always fails, or task that takes its nodes down | After its attempts, 3 by default, or after 3 lost nodes the task is `failed`, in quarantine. The rest of the job continues |
| Server unreachable from an agent | The agent logs the error and retries; registration retries use exponential backoff from 1 s to 15 s |
| Node that returns a wrong result | Accepted, unless the task is [validated](#validating-results) |
| Unknown task or stale attempt | The server answers `404` or `409` and the agent drops the result |

## Not yet handled

- Skipping the retries of a failure that will repeat, such as an invalid module
- A heartbeat interval that grows with the size of the cluster
