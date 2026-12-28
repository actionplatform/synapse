# Architecture

Synapse is a server, agents on your machines, and the programs that send them work. This page shows how the pieces fit, first across repositories and then inside a cluster.

## The repositories

| Repository | What it holds | Ships as |
|---|---|---|
| [synapse](https://github.com/synapseclouddev/synapse) | Server, agent, command line, desktop app, browser worker, Python SDK and this documentation | Binaries, installers and a container image |
| [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud) | One Next.js application with the website, these pages and the dashboard | The site at [app.synapsecloud.dev](https://app.synapsecloud.dev), a container image and the screens of the desktop app |
| [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile) | The Android app and the place of an iOS app, which is not implemented | An APK and a Google Play bundle |
| [synapse-mcp](https://github.com/synapseclouddev/synapse-mcp) | A Model Context Protocol server and a Python library, so that an assistant can use a cluster | The package `synapsecloud-mcp` on PyPI |

```mermaid
flowchart TB
    subgraph clients["Send work and watch it"]
        CLI["synapse CLI"]
        SDK["Python SDK"]
        WEB["Dashboard (synapse-cloud)"]
        DESK["Desktop app"]
        MCP["MCP server (synapse-mcp)"]
    end
    subgraph server["Coordinate"]
        S["synapse server"]
        DB[("SQLite or PostgreSQL")]
    end
    subgraph nodes["Run tasks"]
        AG["synapse agent<br/>macOS, Linux, Windows"]
        DA["Desktop app as agent"]
        BR["Browser page at /join"]
        AN["Android app (synapse-mobile)"]
    end
    CLI --> S
    SDK --> S
    WEB -- "/v1 through the dashboard" --> S
    DESK --> S
    MCP --> S
    S --- DB
    AG --> S
    DA --> S
    BR --> S
    AN --> S
```

Every arrow is a request that starts at its tail. The server connects to no client and no node.

The repositories depend on each other in three places:

- The desktop app builds the dashboard of `synapse-cloud` at the commit in `client/desktop/dashboard.ref`.
- The mobile app builds the agent and the runtime of `synapse` at the release tag in its `Cargo.toml`.
- The website reads `docs/` of `synapse` when its image is built, so a change here reaches the site with the next deploy of the site.

## The hosted service

```mermaid
flowchart LR
    B["Browser"] -- HTTPS --> D["app.synapsecloud.dev<br/>website and dashboard"]
    D -- "/v1" --> S["server.synapsecloud.dev<br/>synapse server"]
    S --- P[("PostgreSQL")]
    A["Agents, CLI, SDK,<br/>MCP server"] -- HTTPS --> S
```

The browser talks only to the address of the dashboard, which forwards `/v1` to the server with the address of the visitor. Agents and the command line go to the server itself. A server of your own needs none of this: see [Deployment](deployment.md).

## Roles in a cluster

The three roles ship in one binary, `synapse`:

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

### Server (`server`)

An axum HTTP server, which also answers [gRPC](protocol-api.md#grpc) for agents. It reads the request, checks who sent it, calls the core and answers. It works on state held in memory and saves it in SQLite or PostgreSQL. Each cluster has its own separate set of agents, modules, tasks and ids, found by a hash of the caller's token:

- **Agents**: registered nodes with their last-seen time and completed counter.
- **Modules**: WebAssembly binaries, keyed by their SHA-256.
- **Tasks**: arguments, limits, input files, output files, status and attempt count.
- **Reaper**: a background loop that visits each cluster every second. It releases the tasks of lost nodes, wakes a node for a task whose delay ended, and at least every 30 seconds deletes old jobs, workflows and unused modules.
- **Workflow controller**: starts each stage of a [workflow](workflows.md#the-server-runs-the-workflow) when the stages it needs end, with no client connected.
- **Reputation**: the compared results of each node key for each module, used to [validate results](scheduling-and-reliability.md#validating-results).
- **Limits**: caps on request size, storage, nodes, jobs and tasks, per cluster and in total. See [Deployment](deployment.md#limits).
- **Live logs**: the last 64 KiB of output of each running command task, kept in memory only.
- **Notifier**: when a task becomes available, wakes one long-polling agent that can take it.
- **Journal**: sends the changes to the SQLite file, or to PostgreSQL with `DATABASE_URL` set. The changes of one cluster keep their order, and the clusters take turns, so the files of one do not hold back the others. Changes that concern more than one cluster keep their place among all. Both share the same statements, except that PostgreSQL takes the new tasks of a job as one list. The rows that many changes of a transaction share are written once. The events of a task are added to their own table one by one, so a step does not write the history again. A request that changes the state is answered after its changes are saved. When the database refuses the row of a task, a workflow or a file, the request fails and the server sends the present row once more.

The server loads the state back when it restarts, unless it was told to [keep it in memory](deployment.md#where-the-state-is-kept): see [Server restarts](scheduling-and-reliability.md#server-restarts). An agent with a saved running task keeps its id and its lease. The others notice the restart (the server answers `404` for their unknown id) and register again.

### Core (`shared/core`)

The rules of nodes, jobs, workflows, artifacts, accounts and pipeline translation, one folder per feature. It has no HTTP routes, and the server, the agent, the CLI and the desktop app call it. See [Development](development.md).

### Agent (`client/agent`)

- Detects OS, architecture, CPU count and total memory, and registers with the server.
- Starts `--concurrency` worker threads. Each thread asks for a task, runs it, and loops.
- Uses [gRPC](protocol-api.md#grpc) for work, logs and files, and the HTTP API when gRPC does not reach the server.
- Caches compiled modules by SHA-256, so a module is downloaded and compiled once per agent.
- Keeps the files of [projects](protocol-api.md#files-and-projects) by SHA-256, up to 2 GiB and half of the free disk, so the next task downloads only what changed, also after a restart. It checks each file the first time it uses it, and again when the file changed. On Windows it checks a file each time it uses it.
- Runs a heartbeat thread for each running task. One heartbeat, with its retries, ends within its interval of 10 seconds.
- Moves files over a gRPC connection of their own, so that a transfer does not hold the heartbeats.
- Sends the new output of a shell or Docker task every second.
- Reports the processor, memory, disk and battery use of its machine.
- Registers with an identifier of its machine, so that one device is one node, and leaves the cluster when it is stopped from an app.
- Re-registers automatically if the server forgets it, and retries registration with backoff (1 s up to 15 s). Each wait has a random part, so the agents of a server that restarted do not all come back at once.

### Android agent (`synapse-mobile`)

A Kotlin app around the same agent and runtime, built as a native library. It is developed in [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile). A foreground service reads the battery, the network and the screen, and pauses the agent while a rule is broken. See [Android agent](android.md).

### Desktop app (`client/desktop`)

A Tauri window around the dashboard, built as static files. The same process runs the server or the agent, and forwards the calls of the window to the cluster. See [Desktop app](desktop.md).

### Browser worker (`server/src/worker`)

Plain JavaScript modules embedded in the server and served at `/join` and `/worker/`. The page takes tasks with the same requests as the agent and runs each one in its own Web Worker. See [Browser worker](browser-worker.md).

### Runtime (`client/runtime`)

A thin wrapper over Wasmtime that enforces memory, fuel and wall-clock limits and exposes two directories to the guest. See [Runtime and sandbox](runtime-and-sandbox.md).

### Link (`shared/link`)

The gRPC service between agent and server: its `.proto` file, the signature of its frames and the client of the agent. See [gRPC](protocol-api.md#grpc).

### Protocol (`shared/protocol`)

Shared request and response types plus a blocking HTTP client used by the agent and the CLI. See [Protocol and API](protocol-api.md).

### CLI (`client/cli`)

The `synapse` binary: `server`, `token`, `login`, `logout`, `reset-password`, `join-token`, `agent`, `nodes`, `describe`, `run`, `workflow`, `workflows`, `cancel`, `drain`, `resume`, `revoke`, `install`, `key`, `release`, `gen-images` and `submit`. See [CLI reference](cli-reference.md).

## Clients outside this repository

| Client | How it connects |
|---|---|
| Dashboard | Signs the owner in and shows nodes, jobs and workflows, runs a command and a workflow, and manages the nodes. The server [translates](protocol-api.md#post-v1workflowstranslate) the pipeline files it opens |
| MCP server | Offers tools to run commands, WebAssembly tasks and workflows, read results and manage nodes. It runs on the machine of the user, or is used at `https://mcp.synapsecloud.dev/mcp` for the hosted service, and calls the same HTTP API, with a session or a key of an application |

## Design principles

1. **Agents initiate every connection.** Nothing connects inward to a device, so NAT and home routers need no configuration.
2. **Pull, not push.** An agent asks for work when it has capacity. Fast machines naturally take more. The server offers only tasks that fit the node.
3. **The runtime enforces limits.** A WebAssembly task cannot exceed its memory, CPU budget or time, regardless of what the module does. Shell commands have a time limit and no sandbox.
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
    Leased --> Failed: failed attempt on the last one, too many lost nodes, or cancelled
    Pending --> Failed: cancelled
    Failed --> Pending: POST /release
    Done --> [*]
    Failed --> [*]
```

## Scope and limits

- Each task runs on one machine and must fit in that machine's memory. A WebAssembly task uses one core.
- Tasks are independent. There is no shared state or messaging between tasks.
- The server is a single process. High availability is not provided.
