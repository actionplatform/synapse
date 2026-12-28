# Protocol and API

All endpoints live under `/v1` on the server (default port `7878`). Bodies are JSON unless noted. The shared types are defined in `shared/protocol/src/lib.rs`.

## Versions

Server and agents update separately. `PROTOCOL_VERSION` in `shared/protocol/src/lib.rs` is the version of what they say to each other, now `1`. It grows only with a change that an older side cannot follow, not with each release.

An agent sends it as `protocol` when it registers. The server accepts its own version and the one before. An agent that sends none has version `0`. Any other version gets `426` with a message that says which side to update. A newer agent is refused, so update the server first.

## Authentication

Every `/v1` endpoint belongs to one cluster, found from the credentials of the request. See [Security](security.md#clusters-and-tokens).

**Clients** send the admin token, or a [session](#post-v1sessions) of the owner:

```http
Authorization: Bearer syn_admin_<64 hex characters>
```

An application sends its own [key](#applications), `syn_key_` and 64 hex characters, in the same header.

Any random token of 32 to 256 visible ASCII characters works as an admin token, except one that starts with `syn_join_` or `syn_key_`. The cluster of a token exists after [`POST /v1/cluster`](#post-v1cluster). Before that its requests, and those of its agents, get `401`.

**Agents** sign each request with their Ed25519 key:

| Header | Content |
|---|---|
| `x-synapse-cluster` | Cluster id: SHA-256, in hex, of `synapse cluster v1`, a newline and the join token |
| `x-synapse-key` | Public key, 64 lowercase hex characters |
| `x-synapse-time` | Unix time in seconds |
| `x-synapse-nonce` | 16 random bytes as 32 lowercase hex characters, new for each request |
| `x-synapse-signature` | Signature, in hex, of the message below |
| `x-synapse-join` | Join token. Only for `POST /v1/agents/register` |

The signed message has eight lines, with no newline at the end:

```text
synapse request v2
<host, with the port unless it is the default one of the scheme, as in the Host header>
<x-synapse-cluster>
<method>
<path with query>
<x-synapse-time>
<x-synapse-nonce>
<SHA-256 of the body, in hex>
```

For `POST /v1/agents/register` the cluster id comes from the join token. The server accepts a time up to 5 minutes from its own, and each nonce of a key once in that period.

Up to version 0.6.0 agents sent no nonce and signed only the method, the path with query, the time and the SHA-256 of the body. The server accepts that signature until 26 January 2027 and then answers `401`.

The join token is `syn_join_` plus the HMAC-SHA256, in hex, of `synapse join v1` with the admin token as the key.

`GET /`, [`GET /ready`](deployment.md#health), the browser worker at `GET /join` and its files under `GET /worker/` need no authentication. They contain no data, and the browser worker asks for the token in the browser. `GET /metrics` takes only the [token of the operator](deployment.md#metrics).

## Errors

Errors carry a short plain-text reason.

| Status | Meaning |
|---|---|
| `400` | Bad email, password, name or recovery link |
| `401` | Bad token, a token without a cluster, an ended session, a wrong email or password, bad or repeated signature, an agent that is too old, or a node that is not admitted. The text `this node was revoked` marks a revoked node, whose agent stops |
| `403` | The route is for the other kind of caller |
| `404` | Not found in this cluster |
| `408` | An upload arrived too slowly |
| `409` | The email or the cluster already has an owner, the state of the task does not allow it, or the agent was replaced |
| `413` | The request body is larger than allowed |
| `422` | The request is not valid, or no node of the cluster can run it |
| `426` | The protocol version of the agent is not accepted |
| `429` | Limit of nodes, jobs, tasks, new clusters or attempts to sign in reached |
| `500` | The change could not be saved in the database |
| `501` | The server has no SMTP, so it sends no recovery link |
| `503` | Too many uploads in progress, or [too many requests](deployment.md#limits) in the last minute. Try again |
| `507` | Storage of the cluster or of the server is full |

## Constants

| Name | Value | Meaning |
|---|---|---|
| Lease | 30 s | How long a claimed task is reserved without a heartbeat |
| Grace window | 30 s | How much longer a silent node keeps its tasks. [Configurable](deployment.md#limits) |
| First retry wait | 2 s | Doubles on each failure, up to 60 s. [Configurable](deployment.md#limits) |
| Heartbeat interval | 10 s | How often an agent renews its lease |
| Usage interval | 5 s | How often an agent reports the use of its machine |
| Long-poll wait | 25 s | Default wait for `/tasks/next` (server caps at 50 s) |
| Log wait | 25 s | Longest wait for new output of a running task |
| Max attempts | 3 | Attempts per task before it is marked failed. 1 for a command. `retries` changes both |
| Max lost nodes | 3 | Nodes a task may lose before it goes to quarantine, or 1 + `retries` if that is more |
| Max file | 64 MiB | Largest module, input or output. Configurable, see [Deployment](deployment.md#limits) |
| Max log | 16 MiB | What an agent sends of the log of a command, or the largest file when that is less. Of a longer log it sends the start and the end, with a note between them |
| Max JSON body | 1 MiB | 16 KiB for `/v1/agents/register`, `/v1/cluster`, `/v1/sessions`, `/v1/sessions/share`, `/v1/sessions/claim` and `/v1/password` |

## Cluster

### `POST /v1/cluster`

Creates the cluster of the admin token in the request, or gives an owner to one that has none. Anyone who reaches the server can call it.

```json
{ "email": "you@example.com", "password": "at least 12 characters" }
```

The email is kept trimmed and in lowercase. The answer is that of `GET /v1/cluster`. Repeating the request with the same token, email and password changes nothing. An email with a cluster gets `409`.

### `GET /v1/cluster`

Describes the caller's cluster. The interface uses it to show the join token.

```json
{
  "id": "1f0c5a7be2d4", "email": "you@example.com", "join_token": "syn_join_...",
  "nodes": 2, "max_nodes": 50,
  "storage_bytes": 1048576, "max_storage_bytes": 268435456,
  "max_upload_bytes": 67108864, "retention_secs": 86400
}
```

`email` is `null` for a cluster without an owner. With the key of an [application](#applications), `application` has its limits and its use of today, and `join_token` is empty.

## Sessions and passwords

### `POST /v1/sessions`

Signs the owner in. No authentication.

```json
{ "email": "you@example.com", "password": "..." }
```

Response: `{ "token": "syn_session_...", "expires_secs": 604800 }`. The token works as a bearer token wherever the admin token does. `POST /v1/sessions/end` ends the session that calls it.

A wrong email and a wrong password get the same `401`. In 15 minutes, one email takes 20 attempts and one public address 50.

### `POST /v1/sessions/share`

Offers an application a session of its own, so that it never sees the password or the token of the owner. The [MCP server](https://github.com/synapseclouddev/synapse-mcp) signs people in this way. The caller brings the admin token or a session, and the SHA-256 of a secret that only the application holds:

```json
{ "secret_sha256": "9f86d081..." }
```

Response: `{ "code": "...", "expires_secs": 60 }`. The code works once. A new one of the same cluster replaces it, and so does a new password. A session opened with a code gets `403`, so it cannot renew itself, and a cluster without an owner gets `409`.

### `POST /v1/sessions/claim`

Opens the session with `{ "code": "...", "secret": "..." }`. No authentication. The answer is that of `POST /v1/sessions`. A wrong secret gets `401` and spends the code.

### `POST /v1/password`

Changes the password with `{ "current": "...", "password": "..." }` and ends every session.

### `POST /v1/password/forgot`

Emails a recovery link to `{ "email": "..." }`. No authentication. It always answers `202`, whether the email has a cluster or not, or `501` on a server without [SMTP](deployment.md#password-recovery). In 15 minutes, one public address takes 10 requests, and one email gets at most 3 links.

### `POST /v1/password/reset`

Sets the password with `{ "token": "...", "password": "..." }`, where the token is the one of the link. It works once, for 30 minutes, and until the server restarts or sends another link. Every session ends.

### `POST /v1/password/local`

Used by [`synapse reset-password`](cli-reference.md#synapse-reset-password). It takes `{ "email": "...", "password": "..." }` and, in `x-synapse-local`, the key that the server wrote on its machine.

## Agents and nodes

### `POST /v1/agents/register`

Registers an agent and returns its id.

```json
{ "protocol": 1, "name": "laptop", "os": "windows", "arch": "x86_64", "cpus": 8, "memory_mb": 8192 }
```

`memory_mb` is what the node offers to tasks. The server never gives it tasks whose limits add up to more. Optional: `shell`, `labels`, `taints` (names that a task must tolerate) and `on_battery`, `device`, `features`, `tools` (the programs found on the machine, as `{ "name": "go", "version": "1.24.2" }`) and `remote_install` (the machine accepts [installations](#post-v1nodeskeyinstall)). `protocol` is the [version](#versions) of the agent. The features are `files`, to give a command a [project](#files-and-projects) and return its files, and `cache`, to keep a [folder](workflows.md#cache) between tasks. `containers_only` is `true` for an agent that refuses commands without an `image`. A task that needs a feature waits for a node that has it.

One device is one node. A registration takes the place of the agent that has the same key or, when the request carries the join token, the same `device`. The completed count, the drained state and the [limits](#put-v1nodeskeylimits) stay, and the tasks of the old agent go back to the queue. The old agent gets `409` with `this device joined the cluster again, and this agent was replaced` when it asks for a task, and stops.

`device` is the SHA-256, in lowercase hex, of three lines without a newline at the end: `synapse device v1`, the cluster id and an identifier of the machine that stays the same after a new installation. The server does not show it, and another value is ignored.

Response: `{ "agent_id": "a-2", "features": ["grpc"], "max_upload_bytes": 67108864 }`, with the `limits` of a node that has any, or `426` when the version of the agent is not accepted.

### `POST /v1/agents/leave?agent_id={id}`

Takes the agent out of the cluster. Its tasks go back to the queue. The key stays admitted.

| Status | Meaning |
|---|---|
| `200` | The agent is gone |
| `404` | Unknown agent id |

A server of an earlier version answers `403`, and the node leaves the list by itself.

### `POST /v1/agents/labels?agent_id={id}`

Changes the labels, the tools and `remote_install` of an agent that is registered. The new values take the place of the old ones, and the node keeps its id and its tasks. Only the agent itself can call it. The agent uses it when Docker starts or stops and when a tool appears, changes or is removed.

```json
{ "labels": ["docker", "linux"], "tools": [{ "name": "go", "version": "1.24.2" }], "remote_install": true }
```

A server of an earlier version answers `404`, and the labels stay as they were at the registration.

### `POST /v1/agents/usage?agent_id={id}`

Reports the current use of the machine of an agent. The server keeps the last 60 reports of a node in memory only.

```json
{
  "cpu_percent": 23.5,
  "memory_used_mb": 6144, "memory_total_mb": 16384,
  "disk_free_mb": 204800, "disk_total_mb": 512000,
  "slots": 8, "on_battery": false
}
```

`cpu_percent`, `disk_free_mb`, `disk_total_mb` and `on_battery` are optional: a node leaves out what its system does not show. Android hides the processor use from apps, so a phone sends no `cpu_percent`. It reports every 15 seconds, and not while it is paused. Another node reports every 5 seconds while it runs a task, and every 15 seconds or when its use changes while it runs none. For the choice of a node, unknown processor use counts as free.

Response: `{}`, with `limits` for a node that has [limits](#put-v1nodeskeylimits) and `install` (`{ "id": "...", "tool": "go" }`) when the owner asked for an [installation](#post-v1nodeskeyinstall). A running agent learns both here.

| Status | Meaning |
|---|---|
| `200` | Recorded |
| `403` | The agent id belongs to another node or is unknown |

A server of an earlier version answers `403`. The agent then tries again once a minute and runs tasks as before.

### `POST /v1/agents/pause?agent_id={id}&paused={true|false}`

Tells that an agent takes no task for now. The node stays in the list as `paused` for one hour after its last report. Asking for a task with `GET /v1/tasks/next` ends the pause, and a pause ends a request for a task that is waiting.

| Status | Meaning |
|---|---|
| `200` | Recorded |
| `404` | Unknown agent id: register again |

A server of an earlier version answers `403`.

### `POST /v1/agents/install?agent_id={id}`

Tells how an installation goes. Only the agent itself can call it. `state` is `running`, `succeeded` or `failed`, and the server keeps the last 4096 characters of `log`.

```json
{ "id": "...", "state": "succeeded", "log": "..." }
```

### `GET /v1/nodes`

Lists registered agents.

```json
[
  {
    "agent_id": "a-1", "name": "desktop", "os": "macos", "arch": "x86_64",
    "cpus": 12, "memory_mb": 16384,
    "state": "online", "running": 0, "completed": 0, "last_seen_secs": 0,
    "reputation": [{ "module_sha": "772c7d1f06a0...", "valid": 12, "invalid": 0 }]
  }
]
```

`usage` holds the last report of the node and `history` its recent `cpu_percent` and `memory_used_mb`, oldest first. Both are absent for a node that sent no report in the last 45 seconds, such as an agent of an earlier version, a paused phone or the browser worker.

`reputation` lists the modules whose results were [compared](scheduling-and-reliability.md#validating-results): `valid` counts the results confirmed in a row and `invalid` all the wrong ones. It belongs to the key of the node.

`state` is one of `online`, `busy`, `paused`, `unknown`, `lost`. See [Scheduling and reliability](scheduling-and-reliability.md#node-states).

`drained` is true for a node that takes no new task. `containers_only` is true for one that refuses the commands without an `image`.

`tools` lists the programs of the machine and their versions, and `remote_install` says whether it accepts installations. `installable` names the tools of the catalog that can be installed on its system. `installs` holds its last 5 installations: `tool`, `state` (`pending`, `running`, `succeeded` or `failed`), `requested_by`, `requested_ms`, `finished_ms` and `log`. A key of an application sees no installation.

### `POST /v1/nodes/{key}/drain` and `POST /v1/nodes/{key}/resume`

`drain` stops new tasks for the node whose key starts with `{key}`. The tasks it is running go on. `resume` undoes it. Both answer `200`, or `404` when no single node has this key.

### `POST /v1/nodes/{key}/revoke`

Refuses the node whose key starts with `{key}` from now on. Its tasks go back to the queue. Answers `200`, or `404` when no single node has this key.

### `PUT /v1/nodes/{key}/limits`

Replaces the [limits](scheduling-and-reliability.md#limits-of-a-node) of the node whose key starts with `{key}`. A field left out has no limit, so `{}` removes them all.

```json
{
  "cpu_millis": 2000,
  "memory_mb": 4096,
  "hours": { "from": 1320, "to": 360 }
}
```

`cpu_millis` counts thousandths of a core, at least 100. `memory_mb` is at least 16. `hours` counts minutes since midnight UTC and may cross midnight.

| Status | Meaning |
|---|---|
| `200` | Saved |
| `400` | A value is out of range |
| `404` | No single node has this key |

`GET /v1/nodes` shows the same object as `limits`, empty for a node without limits. A server of an earlier version leaves the field out.

### `POST /v1/nodes/{key}/install`

Asks a machine to install one tool of the catalog with the package manager of its system: `winget` on Windows, `apt-get` on Linux. No command is taken, only a name.

```json
{ "tool": "go" }
```

The catalog is `cargo`, `cmake`, `dotnet`, `gcc`, `git`, `go`, `java`, `make`, `maven`, `node`, `php`, `python` and `ruby`. `gcc`, `make` and `maven` are not installable on Windows, and nothing is installable on macOS.

Only the owner of the cluster may ask: with the admin token, with a session of the owner, or with a session an application got from the owner. A [key of an application](#authentication) may not. The server records who asked.

| Status | Meaning |
|---|---|
| `200` | The machine gets the order with its next report |
| `403` | Not the owner |
| `404` | No single node has this key |
| `409` | The machine does not allow remote installation, its agent has no rights to install, or it is installing a tool |
| `422` | The tool is not in the catalog, or cannot be installed on this system |

A machine allows remote installation unless it was [turned off](security.md#remote-installation-of-tools) on it. An agent on Linux that is not root and has no sudo without a password says that it cannot install.

## Modules

### `PUT /v1/modules`

Uploads a WebAssembly module as the raw request body. Response: `{ "sha": "<sha256 hex>" }`. Uploading the same bytes twice returns the same hash.

### `GET /v1/modules/{sha}`

Returns the module bytes, or `404`. An agent gets a module only while it holds a task that uses it.

## Files and projects

A project is one exact version of a folder. The server keeps each file once, under its SHA-256, in the store of the modules, so a client sends only what changed.

Where a body holds many files, each one comes after its length, as eight bytes in big endian.

### `POST /v1/files/missing`

Body: `{ "shas": ["<sha256 hex>"] }`. Response: `{ "missing": [...] }`, the files that the server does not have.

### `PUT /v1/files`

Uploads many files in one body. Response: `{ "shas": [...] }`, in the order of the files.

### `PUT /v1/projects`

```json
{ "files": [{ "path": "src/main.rs", "sha": "<sha256 hex>", "size": 120, "executable": true }] }
```

Response: `{ "project": "<sha256 hex>" }`, the value for the `project` field of a task. `executable` is optional. Returns `422` when a file was not uploaded or a path is not valid. A path uses `/`, stays inside the folder, has at most 255 bytes and never contains `.git`. A project has at most 10,000 files.

### `POST /v1/projects/{sha}/files`

Body: `{ "shas": [...] }`. Returns these files of the project in one body. An agent reads a project only while it holds a task that uses it. More than one file answers `413` above 16 MiB or the upload limit, whichever is larger.

The files stay while a task or an open workflow needs them. After that they leave with the unused modules.

## Tasks

### `POST /v1/tasks`

Creates a task in the `staging` state.

```json
{
  "job_id": "job-1798252103",
  "module_sha": "772c7d1f06a0...",
  "args": ["image-resize", "/in", "/out", "256"],
  "input_names": ["img-0000.png", "img-0001.png"],
  "limits": { "memory_mb": 512, "fuel": 9223372036854775807, "timeout_secs": 300 }
}
```

Response: `{ "task_id": 7 }`. Returns `422` if `module_sha` was never uploaded, or if [no node of the cluster can run the task](scheduling-and-reliability.md#failing-at-submission).

Optional fields:

| Field | Default | Meaning |
|---|---|---|
| `command` | none | Shell command to run in place of a module |
| `runs_on` | `[]` | Labels the node must have |
| `image` | none | Container image of the command |
| `shell` | `sh` | Shell of the command, `sh` or `cmd`. `cmd` needs a Windows node |
| `env` | `{}` | Environment variables of the command |
| `wait_for_node` | `false` | Queue the task even if no node can run it yet |
| `validate` | `false` | [Compare the results](scheduling-and-reliability.md#validating-results) of different nodes. Not for commands |
| `retries` | none | Attempts after the first one, 0 to 10. Without it a module gets 2 and a command none. A server of an earlier version drops the field |
| `cpu_millis` | `0` | Thousandths of a CPU [reserved](scheduling-and-reliability.md#placement) on the node |
| `disk_mb` | `0` | Free disk that the node must [report](scheduling-and-reliability.md#placement) before the task starts |
| `avoid` | `[]` | Labels the node must not have |
| `tolerates` | `[]` | Taints of a node that do not matter to the task |
| `requires` | `[]` | [Tools](workflows.md#tools) the node must have |
| `request_key` | none | Name of the request, up to 255 bytes, so that [sending it again](#sending-a-request-again) does not run it twice |
| `project` | none | Digest of the [project](#files-and-projects) the command starts in |
| `artifacts` | `[]` | Patterns of the files the command returns as outputs, such as `dist/**/*.whl`, at most 64. Only for commands |
| `patch` | `false` | Returns the changes the command made to its project as the output `changes.patch` |
| `cache` | none | Name of a [folder of the machine](workflows.md#cache) that stays between tasks: up to 64 letters, digits, `-`, `_` and `.`. Only for commands |

`*` in a pattern does not cross a `/`, and `**` does. A pattern also finds files that Git ignores, and never a link. The names of these outputs contain `/`. In a URL, write it as `%2F`.

`changes.patch` is for `git apply`. It has no output when nothing changed. It leaves out the files that a pattern returns and the new files that `.gitignore` names. Lines at its start that begin with `# changed, not in this patch:` name binary files, files above 4 MiB and files that became links.

The files and the patch come back when the command fails too, so a test report is there after a failed test.

The answers of this route and of `POST /v1/workflows` have `storage_left_bytes` when less than a tenth of the storage of the cluster is left.

#### Sending a request again

A client that got no answer does not know whether its request arrived. With a `request_key` it can send the same body again: the server returns the first task with `"repeated": true` and creates nothing. When `ready` then answers `409`, the task was already sent. The same key with another body answers `409`. The key lives as long as the task, also after a restart of the server. To run failed work again, use a new key.

### `PUT /v1/tasks/{id}/inputs/{name}`

Uploads one input file as the raw body. Returns `404` for an unknown task, `400` for a name that is not in `input_names` and `409` once the task was sent.

### `POST /v1/tasks/{id}/ready`

Moves the task from `staging` to `pending` so agents can claim it. Returns `422` if any name in `input_names` has not been uploaded, `409` if the task was already sent and `404` for an unknown task.

### `POST /v1/tasks/{id}/release`

Queues a [quarantined](scheduling-and-reliability.md#quarantine) task again, with a new set of attempts. Only for the cluster admin.

| Status | Meaning |
|---|---|
| `200` | Queued |
| `409` | The task is not in quarantine |
| `404` | Unknown task |

### `GET /v1/tasks/{id}`

Returns one task to the cluster admin, in the [format of a job](#get-v1jobsid) plus `events` and `nodes`. Returns `404` for an unknown task.

```json
{
  "events": [{ "at_ms": 1790000000000, "kind": "started", "node": "laptop", "detail": null }],
  "nodes": [{ "node": "laptop", "lacks": ["the label gpu"] }],
  "held": null
}
```

`kind` is `queued`, `started`, `failed`, `lost`, `returned`, `released`, `cancelled` or `finished`. `returned` is an attempt that [did not reach its node](scheduling-and-reliability.md#leases). The server keeps the last 32 events of a task. `nodes` is filled only while the task is `pending`; an empty `lacks` means the node can take it. `held` says why a `pending` task of an [application](#applications) waits for its limits, whatever the nodes have.

### `GET /v1/tasks/next?agent_id={id}&wait={seconds}`

Long-poll used by agents to claim work.

| Status | Meaning |
|---|---|
| `200` | A task was leased. Body is an assignment (below) |
| `204` | Nothing available within `wait` seconds |
| `404` | Unknown `agent_id`. The agent should register again |

Assignment:

```json
{
  "task_id": 7, "attempt_id": 1, "module_sha": "772c7d1f06a0...",
  "args": ["image-resize", "/in", "/out", "256"],
  "input_names": ["img-0000.png"],
  "limits": { "memory_mb": 512, "fuel": 9223372036854775807, "timeout_secs": 300 }
}
```

### `GET /v1/tasks/{id}/inputs/{name}`

Returns an input file, or `404`. An agent gets the inputs only of a task it holds.

### `POST /v1/tasks/{id}/heartbeat?agent_id={id}&attempt_id={n}`

Renews the lease of a running task.

| Status | Meaning |
|---|---|
| `200` | Lease renewed |
| `409` | The task is not leased to this agent and attempt (lost, completed or reassigned) |
| `404` | Unknown task |

### `POST /v1/tasks/{id}/log?agent_id={id}&attempt_id={n}&offset={bytes}`

Sends the new output of a running command task as the raw body. `offset` is the position of its first byte in the whole output. The server keeps the last 64 KiB in memory, and a retried task starts an empty log. Only the agent and attempt that hold the task can call it; others get `409`.

### `GET /v1/tasks/{id}/log`

Returns the log of a task to the cluster admin: `output.log` once it was uploaded, and the kept tail before that.

### `PUT /v1/tasks/{id}/outputs/{name}?agent_id={id}&attempt_id={n}`

Uploads one output file as the raw body. Only the agent and attempt that hold the task can call it; others get `409`. An agent that sends no query, as older ones do, only has to hold the task.

### `POST /v1/tasks/{id}/complete`

Reports the end of an attempt.

```json
{
  "agent_id": "a-1", "attempt_id": 1,
  "outcome": "Completed", "completed": true,
  "fuel_used": 3182069155, "elapsed_ms": 855
}
```

| Status | Meaning |
|---|---|
| `200` | Recorded |
| `403` | The agent id belongs to another node |
| `409` | The task is not leased to this agent and attempt. This result is discarded |
| `404` | Unknown task |

When `completed` is `true` the task becomes `done` and the result is final, unless the task is validated and waits for another node to confirm it. The answer is the same in both cases. The same result sent again, after an answer that did not arrive, is accepted and changes nothing. When it is `false` the task is queued again after a wait, or marked `failed` after the last attempt.

### `GET /v1/tasks/{id}/outputs/{name}`

Returns an output file, or `404`.

## Jobs

A job is just a label (`job_id`) shared by several tasks.

### `GET /v1/jobs/{id}`

```json
{
  "job_id": "job-1798252103",
  "total": 8, "staging": 0, "pending": 0, "running": 0, "done": 8, "failed": 0,
  "tasks": [
    {
      "task_id": 1, "status": "done", "attempts": 1,
      "agent": "agent-a", "elapsed_ms": 855,
      "outcome": "Completed", "outputs": ["img-0000.png"], "log": false,
      "quarantined": false, "retry_in_secs": null,
      "results": 0, "validated": false
    }
  ]
}
```

Task `status` is one of `staging`, `pending`, `running`, `done`, `failed`. The `outcome` of a task that is `running` tells how the attempt before ended, or that its node went silent. `quarantined` marks a failed task that `POST /v1/tasks/{id}/release` can queue again, and `retry_in_secs` is the wait left before the next attempt. For a task sent with `validate`, `results` counts the results received and `validated` is `true` when two of them were equal. A task that is `done` with one result came from a trusted node. `log` is `true` when [the log of the task](#get-v1tasksidlog) has content.

A client that waits asks for less. `?compact=true` answers the counts with no task. `?since=<ms>` adds `now`, the time of the server in milliseconds, and lists only the tasks that ended at or after `since`. Start with `since=0` and then send the last `now`.

### `POST /v1/jobs`

Creates many tasks of one job in one request: all of them, or none.

```json
{
  "request_key": "nightly-42",
  "tasks": [
    { "job_id": "nightly", "module_sha": "", "args": [], "input_names": [], "command": "make part-1", "limits": { "memory_mb": 512, "fuel": 0, "timeout_secs": 300 } },
    { "job_id": "nightly", "module_sha": "", "args": [], "input_names": [], "command": "make part-2", "limits": { "memory_mb": 512, "fuel": 0, "timeout_secs": 300 } }
  ]
}
```

Response: `{ "task_ids": [7, 8] }`, in the order of the request.

Each task has the fields of [`POST /v1/tasks`](#post-v1tasks), and all have the same `job_id`. A request holds at most 10,000 tasks and 8 MiB. A task without `input_names` is queued at once. One with inputs waits in `staging` for them and for its `ready`, as usual.

`request_key` is optional and names the whole request: [sent again](#sending-a-request-again), it answers the same ids with `"repeated": true`. The key of a single task is not used here.

| Status | Meaning |
|---|---|
| `409` | The key was used for another request, or the job belongs to another application |
| `422` | The list is empty or too long, has more than one job, or has a task that cannot run. The answer names the first such task, counted from 1 |
| `429` | The tasks do not fit in the [limits](deployment.md#limits) of the cluster |

### `GET /v1/jobs`

Returns the 10 most recent jobs in the same format.

### `POST /v1/jobs/{id}/cancel`

Ends the open tasks of a job. They become `failed` with the outcome `cancelled`. The machine that runs one of them kills it at its next heartbeat or log report, within about 10 seconds. Answers `404` for an unknown job and `409` for one that already ended. Cancelling the job of a workflow stage fails that stage.

### `DELETE /v1/jobs/{id}/files`

Deletes the outputs of the tasks of a finished job, except `output.log`. The job stays in the history. Answers `{"freed_bytes": 67108864}`.

| Status | Meaning |
|---|---|
| `200` | Deleted, or there was nothing to delete |
| `404` | Unknown job |
| `409` | The job has not ended, or a stage that has not started will read its files |

## Workflows

The server starts the stages of a workflow in order and saves their progress. All these routes take the admin token.

### `POST /v1/workflows`

Body, up to 8 MiB: `{"stages": [...]}`, from 1 to the [limit of jobs](deployment.md#limits) of the cluster. Response: `{"id": "wf-1767225600000"}`. A `request_key` beside `stages` works as in [tasks](#sending-a-request-again).

| Field | Default | Description |
|---|---|---|
| `name` | required | Unique in the workflow. The job of the stage is `<workflow id>-<name>` |
| `command` | required | Shell command |
| `needs` | `[]` | Names of the stages that must end first |
| `when` | `success` | Runs when all its needs succeeded (`success`), when one failed (`failure`) or in both cases (`always`). `never` skips it |
| `optional` | `false` | A failure counts as a success for the workflow and for later stages |
| `shards` | `1` | Tasks of the stage. Each gets `SYNAPSE_SHARD` and `SYNAPSE_SHARDS` |
| `runs_on`, `requires`, `avoid`, `tolerates`, `image`, `shell`, `env`, `retries`, `project`, `artifacts`, `patch`, `cache` | as in [tasks](#post-v1tasks) | The label `docker` is added for an image and `windows` for `cmd` |
| `files_from` | `[]` | Stages among `needs` whose `artifacts` and patch the command finds in `needs/<stage>/<shard>/`, the first shard being 1. See [files between jobs](workflows.md#files-between-jobs) |
| `memory_mb`, `cpu_millis`, `disk_mb`, `timeout_secs` | `0`, `0`, `0`, `3600` | Resources and time limit of each task |
| `label`, `summary` | none | Text for people in place of the name and the command |
| `groups`, `reports` | `[]`, `false` | Pass results and small outputs of a stage to later ones, in environment variables |

A stage with a mistake, or that no connected node can run, is refused with `422` and its name.

### `POST /v1/workflows/translate`

Reads a pipeline file and answers with the stages to send to `POST /v1/workflows`. It runs and stores nothing.

Body, up to 1 MiB: `text`, the file. For GitHub Actions and Jenkins also `repository` (`owner/name` or a Git URL), `ref` and `inputs`, an object of texts. All but `text` are optional.

| Field of the answer | Description |
|---|---|
| `format` | `synapse`, `github` or `jenkins`, found from the text |
| `stages` | The stages, in the order of the file. Empty when the file has a mistake |
| `notes` | List of `level` and `message`. A `gap` is left out, a `change` works differently |
| `parameters` | The inputs of the pipeline: `name`, `description`, `type` (`string`, `boolean` or `choice`), `options`, `value` and `required` |
| `sources` | Code of other people that the nodes download and run |
| `checkout` | `true` when the pipeline needs the code of its repository |
| `problem` | `null`, or `message` with the `line` and the `column` when known. Do not run a file with a problem |

Show `gap` notes and `sources` to a person before you send the stages. Files of public actions come from `raw.githubusercontent.com`. Two translations of a cluster run at once and others wait up to 20 seconds, then get `503`.

### `GET /v1/workflows`

The 50 most recent, each with `id`, `status` (`running`, `done`, `failed` or `cancelled`), `created_ms`, `finished_ms`, `stages` and `settled`, the number of stages that ended.

### `GET /v1/workflows/{id}`

The same `id`, `status` and times, with `now` and the list of `stages`. Each has its `state` (`waiting`, `queued`, `running`, `done`, `failed`, `skipped` or `cancelled`), the `reason` it waits or failed, `job_id`, `shards`, `shards_done` and `shards_failed`.

### `POST /v1/workflows/{id}/cancel`

Removes the queued tasks, takes back the running ones and starts nothing else. An agent learns it from the `409` of its next heartbeat and kills the command.

| Status | Meaning |
|---|---|
| `200` | Cancelled |
| `404` | Unknown workflow |
| `409` | The workflow already ended |

### `DELETE /v1/workflows/{id}/files`

The same for all the stages of a finished workflow. Answers `404` for an unknown workflow and `409` for one that has not ended.

## Job history

Read in parts, for operators only. Times are milliseconds since the Unix epoch.

### `GET /v1/history`

One page of jobs, newest first. All parameters are optional.

| Parameter | Meaning |
|---|---|
| `limit` | Page size, 1 to 100. Default 50. |
| `cursor` | `next_cursor` of the page before. |
| `order` | `asc` for oldest first. |
| `status` | `running`, `queued`, `done` or `failed`. |
| `search` | Part of the job id. |
| `workflow` | A job id, or the part before its last `-`. |
| `node` | Name of a node that ran a task of the job. |
| `application` | Name of the [application](#applications) that sent the job. An application always gets its own jobs. |
| `from`, `to` | Creation period. |
| `min_ms`, `max_ms` | Duration. |
| `since` | `created_ms:id` of a job. `newer` counts the jobs created after it, up to 1000. |

```json
{
  "items": [
    {
      "id": "wf-1798252103000-test", "status": "running",
      "total": 8, "completed": 7, "running": 1, "failed": 0, "queued": 0,
      "created_ms": 1798252103000, "started_ms": 1798252104000, "finished_ms": null
    }
  ],
  "next_cursor": null, "total": 1, "newer": 0, "now": 1798252116000
}
```

`application` is in the jobs that an application sent. `total` counts every job the server holds for the cluster. Finished jobs leave after the retention period.

### `GET /v1/history/{job}`

One job in the format of `items`, with `now`. `404` when the server no longer holds it.

### `GET /v1/history/{job}/tasks`

`limit`, `cursor` and `status` as above. Returns `{ "items": [...], "next_cursor": 42 }`, where each item is a task as in `GET /v1/jobs/{id}`.

### `GET /v1/history/{job}/tasks/{id}`

One task.

### `GET /v1/history/{job}/tasks/{id}/log`

The last lines of a log. `bytes` sets the size, up to 128 KiB (default 32 KiB). `before` reads what ends before that position. Returns `{ "start": 0, "end": 120, "first": 0, "text": "..." }`, where `first` is the oldest position the server keeps.

`total` is where the output ends now. `from` reads forward: the lines from that position on, up to `bytes`. Send the `end` of the answer as the next `from`, until it is equal to `total`, and nothing is missed or read twice. It takes `wait` as `after` does.

`errors=true` returns only the lines that look like errors, with the lines around them, and the last lines of the log. `[...]` marks what was left out. `bytes` limits it. The first errors win when not all of them fit.

To follow a running task, send the `end` of the last answer as `after` and a `wait` in seconds, up to 25. The server holds the request while the log still ends at `after`, and answers as soon as there is new output, the task stops running or the wait is over. The answer has the same format, with the last lines. It comes at once without these parameters, for a task that is not running, and when 64 requests of the cluster already wait. A server before 0.12.0 ignores both parameters, so a reader that got nothing new at once must pause before it asks again.

## gRPC

From release 0.17.0 an agent can ask for work, keep its leases, send logs and move files over gRPC, on the port of the HTTP API. The registration answers `"features": ["grpc"]` when the server has it. Everything else, such as the registration, the usage reports and the end of a task, stays on the HTTP API, which goes on answering all of its routes.

[`agent.proto`](https://github.com/synapseclouddev/synapse/blob/master/shared/link/proto/agent.proto) describes the service `synapse.v1.Agent`:

| Method | What it does | Same rules as |
|---|---|---|
| `Work` | One stream for an agent. It asks for tasks, gets them, and keeps their leases. The server tells within about a second when it takes a task back, such as after a cancel | `GET /v1/tasks/next`, `POST /v1/tasks/{id}/heartbeat` |
| `Log` | One stream for the logs of all the tasks of an agent | `POST /v1/tasks/{id}/log` |
| `Read` | Sends a module, an input or files of a project in parts of 256 KiB | `GET /v1/modules/{sha}`, `GET /v1/tasks/{id}/inputs/{name}`, `POST /v1/projects/{digest}/files` |
| `Write` | Takes one output in parts | `PUT /v1/tasks/{id}/outputs/{name}` |

- **Signature of the call.** The metadata has the headers of a [signed request](#authentication), for the method `POST`, the path of the call and an empty body.
- **Signature of each frame.** The agent signs each message with the same key. The text is `synapse frame v1`, the nonce of the call, the number of the frame from 0 and the SHA-256 of its content, one in each line. So a frame cannot be changed, repeated, moved or used in another call.
- **Refusals.** An answer inside a stream has the status and the reason of the HTTP API. A call that ends with an error has the status in the metadata `synapse-status`.
- **HTTP/1.1.** The server answers `505` to a call that did not reach it over HTTP/2.
- **Time.** The server ends a stream after 5 minutes, or after a minute in which the agent said nothing and asked for nothing.

See [what a proxy needs](deployment.md#grpc-through-a-proxy).

## Applications

The owner gives a program, such as a build server or an assistant, a key of its own. The key sends work within the limits of the owner and reads only that work. From release 0.16.0.

| Request | With the key of an application |
|---|---|
| `POST /v1/tasks`, `POST /v1/jobs`, `POST /v1/workflows`, `POST /v1/workflows/translate`, `PUT /v1/modules`, `PUT /v1/files`, `POST /v1/files/missing`, `PUT /v1/projects` | Yes, within its limits |
| `GET /v1/jobs`, `GET /v1/history`, `GET /v1/workflows` | Only its own work |
| Requests about one task, job or workflow, `cancel` and the deletion of files included | Its own. `404` for the others |
| `GET /v1/nodes`, `GET /v1/cluster` | Yes, without the email and the join token |
| Everything else | `403` |

The id of a job of an application takes letters, digits, `-`, `_` and `.`, and does not start with `wf-`. An application cannot add a task to the job of someone else, and neither can the owner to the job of an application: both get `409`. The [cache](workflows.md#cache) of an application is apart from the caches of the owner and of other applications.

### `POST /v1/applications`

```json
{
  "name": "ci",
  "rules": { "max_secs": 1800, "max_cpu_millis": 4000, "max_memory_mb": 8192, "max_tasks": 8, "daily_cpu_secs": 36000, "containers_only": true }
}
```

Every rule is optional. A rule left out sets no limit. Commands run with or without a container unless `containers_only` is `true`.

| Rule | Limits | Above it |
|---|---|---|
| `max_secs` | `timeout_secs` of a task | `422` |
| `max_cpu_millis` | `cpu_millis` of a task, which gets this value when it asks for none. The agent also slows the command down to it | `422` |
| `max_memory_mb` | `memory_mb` of a task, which gets this value when it asks for none | `422` |
| `max_tasks` | Tasks running at the same time | The others wait |
| `daily_cpu_secs` | CPU time of a day, which starts at midnight UTC | `429` for new work. What is queued waits for the next day |
| `containers_only` | Commands without an `image`, when it is `true` | `403` |

The CPU time of an attempt is its duration times the CPUs it reserved, and at least one CPU. Running tasks count, and are not stopped when the day runs out. An agent of an earlier version reserves the CPUs and does not slow the command down.

The answer has the key. The server keeps only its digest, so the key is never shown again:

```json
{
  "key": "syn_key_...",
  "application": { "name": "ci", "rules": { "max_secs": 1800 }, "created_ms": 1798252103000, "running": 0, "cpu_secs_today": 0 }
}
```

A name has up to 40 letters, digits, `-` and `_`. A cluster holds 100 applications. Only the owner manages them, with the admin token or a session, and not with a [shared session](#post-v1sessionsshare).

### `GET /v1/applications`

Lists the applications in the format above, without their keys.

### `POST /v1/applications/{name}/rules`

Replaces every rule. Body: the `rules` above.

### `POST /v1/applications/{name}/revoke`

Ends the key and cancels the open jobs and workflows of the application. The history keeps its name.

## Service

### `GET /`

Names the service and its version. No authentication. Use it as a health check.

```json
{ "service": "synapse-server", "version": "0.17.2" }
```

## Example with curl

```bash
TOKEN=syn_admin_...
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7878/v1/nodes
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7878/v1/jobs
```
