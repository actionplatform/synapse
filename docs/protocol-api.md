# Protocol and API

All endpoints live under `/v1` on the server (default port `7878`). Bodies are JSON unless noted. The shared types are defined in `crates/protocol/src/lib.rs`.

## Authentication

Every `/v1` endpoint requires a bearer token:

```http
Authorization: Bearer <token>
```

A missing or wrong token returns `401 Unauthorized`. The dashboard page at `GET /` is the only unauthenticated route; it contains no data and asks for the token in the browser.

## Constants

| Name | Value | Meaning |
|---|---|---|
| Lease | 30 s | How long a claimed task is reserved without a heartbeat |
| Heartbeat interval | 10 s | How often an agent renews its lease |
| Long-poll wait | 25 s | Default wait for `/tasks/next` (server caps at 50 s) |
| Max attempts | 3 | Attempts per task before it is marked failed |
| Max body | 1 GiB | Largest request body the server accepts |

## Agents and nodes

### `POST /v1/agents/register`

Registers an agent and returns its id.

```json
{ "name": "laptop", "os": "windows", "arch": "x86_64", "cpus": 8, "memory_mb": 8192 }
```

Response: `{ "agent_id": "a-2" }`

### `GET /v1/nodes`

Lists registered agents.

```json
[
  {
    "agent_id": "a-1", "name": "desktop", "os": "macos", "arch": "x86_64",
    "cpus": 12, "memory_mb": 16384,
    "state": "online", "running": 0, "completed": 0, "last_seen_secs": 0
  }
]
```

`state` is one of `online`, `busy`, `unknown`, `lost`. See [Scheduling and reliability](scheduling-and-reliability.md#node-states).

## Modules

### `PUT /v1/modules`

Uploads a WebAssembly module as the raw request body. Response: `{ "sha": "<sha256 hex>" }`. Uploading the same bytes twice returns the same hash.

### `GET /v1/modules/{sha}`

Returns the module bytes, or `404`.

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

Response: `{ "task_id": 7 }`. Returns `422` if `module_sha` was never uploaded.

### `PUT /v1/tasks/{id}/inputs/{name}`

Uploads one input file as the raw body. Returns `404` for an unknown task.

### `POST /v1/tasks/{id}/ready`

Moves the task from `staging` to `pending` so agents can claim it. Returns `422` if any name in `input_names` has not been uploaded, and `404` for an unknown task.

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

Returns an input file, or `404`.

### `POST /v1/tasks/{id}/heartbeat?agent_id={id}&attempt_id={n}`

Renews the lease of a running task.

| Status | Meaning |
|---|---|
| `200` | Lease renewed |
| `409` | The task is not leased to this agent and attempt (expired, completed or reassigned) |
| `404` | Unknown task |

### `PUT /v1/tasks/{id}/outputs/{name}`

Uploads one output file as the raw body. Returns `409` once the task is already `done`.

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
| `409` | The task was already completed. This result is discarded |
| `404` | Unknown task |

When `completed` is `true` the task becomes `done` and the result is final. When it is `false` the task is requeued, or marked `failed` after the third attempt.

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
      "outcome": "Completed", "outputs": ["img-0000.png"]
    }
  ]
}
```

Task `status` is one of `staging`, `pending`, `running`, `done`, `failed`.

### `GET /v1/jobs`

Returns the 10 most recent jobs in the same format. Used by the dashboard.

## Dashboard

### `GET /`

Serves the single-page dashboard (HTML). No authentication.

## Example with curl

```bash
TOKEN=my-secret
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7878/v1/nodes
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7878/v1/jobs
```
