# Architecture

Synapse has three roles that all ship in one binary, `synapse`:

| Role | Command | Responsibility |
|---|---|---|
| Server | `synapse server` | Holds the queue, modules, inputs, outputs and node registry. Serves the API and the browser worker page |
| Agent | `synapse agent` | Runs on each machine. Pulls tasks, executes them in a sandbox, uploads results |
| Client | `synapse submit`, `synapse workflow`, `synapse nodes` | Submits jobs and workflows and inspects the cluster |

## Data flow

```mermaid
sequenceDiagram
    participant C as Client (submit)
    participant S as Server
    participant A as Agent

    C->>S: PUT /v1/modules (task.wasm)
    S-->>C: sha256
    C->>S: POST /v1/tasks (args, input names, limits)
    C->>S: PUT /v1/tasks/{id}/inputs/{name}
    C->>S: POST /v1/tasks/{id}/ready
    A->>S: GET /v1/tasks/next (long-poll)
    S-->>A: assignment (task, attempt, module sha, args, limits)
    A->>S: GET module and inputs
    A->>A: run in Wasmtime sandbox
    loop every 10 s
        A->>S: POST /heartbeat
    end
    loop every 1 s, shell and Docker tasks only
        A->>S: POST /log (new output)
        C->>S: GET /v1/tasks/{id}/log
    end
    A->>S: PUT /outputs/{name}
    A->>S: POST /complete
    C->>S: GET /v1/jobs/{id} (poll)
    C->>S: GET /outputs/{name}
```

## Components

### Server (`crates/server`)

An axum HTTP server that works on state held in memory and saves it in SQLite or PostgreSQL. Each cluster has its own separate set of agents, modules, tasks and ids, found by a hash of the caller's token:

- **Agents**: registered nodes with their last-seen time and completed counter.
- **Modules**: WebAssembly binaries, keyed by their SHA-256.
- **Tasks**: arguments, limits, input files, output files, status and attempt count.
- **Reaper**: a background loop that runs every second, releases the tasks of lost nodes and deletes old jobs, unused modules and empty clusters.
- **Workflow controller**: starts each stage of a [workflow](workflows.md#the-server-runs-the-workflow) when the stages it needs end, with no client connected.
- **Reputation**: the compared results of each node key for each module, used to [validate results](scheduling-and-reliability.md#validating-results).
- **Limits**: caps on request size, storage, nodes, jobs and tasks, per cluster and in total. See [Deployment](deployment.md#limits).
- **Live logs**: the last 64 KiB of output of each running command task, kept in memory only.
- **Notifier**: wakes long-polling agents when a task becomes available.
- **Journal**: sends each change in order to the SQLite file, or to PostgreSQL with `DATABASE_URL` set. Both share the same statements. A request that changes the state is answered after its changes are saved.

The server loads the state back when it restarts, unless it was told to [keep it in memory](deployment.md#where-the-state-is-kept): see [Server restarts](scheduling-and-reliability.md#server-restarts). In both cases agents notice (the server answers `404` for their unknown id) and register again.

### Agent (`crates/agent`)

- Detects OS, architecture, CPU count and total memory, and registers with the server.
- Starts `--concurrency` worker threads. Each thread long-polls for a task, runs it, and loops.
- Caches compiled modules by SHA-256, so a module is downloaded and compiled once per agent.
- Runs a heartbeat thread for each running task.
- Sends the new output of a shell or Docker task every second.
- Re-registers automatically if the server forgets it, and retries registration with backoff (1 s up to 15 s).

### Android agent (`apps/android` and `crates/android`)

A Kotlin app around the same agent and runtime, built as a native library. A foreground service reads the battery, the network and the screen, and pauses the agent while a rule is broken. See [Android agent](android.md).

### Desktop app (`apps/desktop`)

A Tauri window around the dashboard, built as static files. The same process runs the server or the agent, and forwards the calls of the window to the cluster. See [Desktop app](desktop.md).

### Browser worker (`crates/server/src/worker`)

Plain JavaScript modules embedded in the server and served at `/join` and `/worker/`. The page takes tasks with the same requests as the agent and runs each one in its own Web Worker. See [Browser worker](browser-worker.md).

### Runtime (`crates/runtime`)

A thin wrapper over Wasmtime that enforces memory, fuel and wall-clock limits and exposes two directories to the guest. See [Runtime and sandbox](runtime-and-sandbox.md).

### Protocol (`crates/protocol`)

Shared request and response types plus a blocking HTTP client used by the agent and the CLI. See [Protocol and API](protocol-api.md).

### CLI (`apps/cli`)

The `synapse` binary: `server`, `token`, `join-token`, `agent`, `nodes`, `run`, `workflow`, `workflows`, `cancel`, `drain`, `resume`, `revoke`, `release`, `gen-images` and `submit`. See [CLI reference](cli-reference.md).

## Design principles

1. **Agents initiate every connection.** Nothing connects inward to a device, so NAT and home routers need no configuration.
2. **Pull, not push.** An agent asks for work when it has capacity. Fast machines naturally take more. The server offers only tasks that fit the node.
3. **The runtime enforces limits.** A task cannot exceed its memory, CPU budget or time, regardless of what the module does.
4. **Tasks are idempotent units.** The server may run a task more than once, and only the result of the current attempt counts.
5. **One artifact everywhere.** A WebAssembly module runs unchanged on every OS and CPU the agent supports, and in a browser.

## Task lifecycle

```mermaid
stateDiagram-v2
    [*] --> Staging: POST /v1/tasks
    Staging --> Pending: POST /ready (all inputs uploaded)
    Pending --> Leased: agent claims (attempt n)
    Leased --> Done: complete (success)
    Leased --> Pending: result to be confirmed by another node (validated tasks)
    Leased --> Pending: lost node, or failed attempt with attempts left, after a wait
    Leased --> Failed: failed attempt on the last one, or too many lost nodes
    Failed --> Pending: POST /release
    Done --> [*]
    Failed --> [*]
```

## Scope and limits

- Each task runs on one machine, on one core, and must fit in that machine's memory.
- Tasks are independent. There is no shared state or messaging between tasks.
- The server is a single process. High availability is not provided.
