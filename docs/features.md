# Features

What Synapse does today, and where each feature is described. Work that is not released is in the [Roadmap](roadmap.md).

Release 0.12.0 adds these, so a server or a client of an earlier release does not have them: cancelling a job sent on its own, application sessions, one node per device, moving the tasks of a lost or revoked node at once, a revoked machine that stops, waiting reads of a log and the machine usage of phones.

## Run work

| Feature | What it does |
|---|---|
| One command | `synapse run` sends a shell command to a free machine and returns its output. [CLI](cli-reference.md) |
| WebAssembly jobs | `synapse submit` splits a folder of files into batches, runs a module on them and downloads the results. [Writing tasks](writing-tasks.md) |
| Workflows | YAML jobs with dependencies, shards, labels, memory and Docker images, driven by the server. [Workflows](workflows.md) |
| GitHub Actions and Jenkins | The dashboard runs workflow files and Jenkinsfiles as workflows. [Details](workflows.md#github-actions-and-jenkins) |
| Python SDK | Futures, retries and resource limits from Python. [Python SDK](python-sdk.md) |
| Assistants | The [MCP server](https://github.com/synapseclouddev/synapse-mcp) lets an MCP client use the cluster |

## Machines

| Feature | What it does |
|---|---|
| macOS, Linux and Windows agents | One binary, outbound connections only. [Deployment](deployment.md) |
| Desktop app | Runs a server or joins a cluster, with the dashboard in a window. [Desktop app](desktop.md) |
| Android app | Runs WebAssembly tasks, and shell commands in a companion app without the node key, under rules about battery, temperature, network and time. [Android agent](android.md) |
| Browser node | A page at `/join` runs small WebAssembly tasks while it is visible. [Browser worker](browser-worker.md) |
| One node per device | A machine that joins again takes the place of its old entry |
| Machine usage | Processor, memory, disk and battery of each node |
| Device limits | Processor cores, memory and hours that the tasks may use on each machine, from release 0.14.0. [Limits of a node](scheduling-and-reliability.md#limits-of-a-node) |

## Scheduling and reliability

| Feature | What it does |
|---|---|
| Placement | By memory, CPU reservation, labels and taints. [Placement](scheduling-and-reliability.md#placement) |
| Lost machines | Leases, heartbeats and a grace window move work to another node. [Lost nodes](scheduling-and-reliability.md#lost-nodes) |
| Retries and quarantine | A wait that doubles between attempts, and a quarantine for tasks that keep failing |
| Result validation | Two or three nodes compare the output files, with reputation and spot checks. [Validating results](scheduling-and-reliability.md#validating-results) |
| Cancel | `synapse cancel` stops a workflow or a job. [CLI](cli-reference.md) |
| Containers only | A machine can refuse the commands that name no container image, from release 0.16.0. [CLI](cli-reference.md#synapse-agent) |
| Drain, resume and revoke | Stop new work for a node, or shut it out |
| gRPC | Agents get tasks, send logs and move files over streams, and learn at once that a task was cancelled. HTTP stays for all the others and where a proxy does not pass gRPC. From release 0.17.0. [API](protocol-api.md#grpc) |
| Live logs | Output of shell and Docker tasks while they run |
| Job history | Jobs, tasks and logs in pages, with filters. [API](protocol-api.md#job-history) |

## Server

| Feature | What it does |
|---|---|
| Isolated clusters | One server holds many clusters, each with its own owner and tokens |
| Accounts | Email and password, sessions of 7 days, password recovery by email or on the server. [Security](security.md) |
| Application sessions | An application gets a session of its own, without the password or the token of the owner. In the server after release 0.11.1. [API](protocol-api.md#post-v1sessionsshare) |
| Keys of applications | A program gets a key with limits of time, CPU, memory and use, and a history of its own, from release 0.16.0. [API](protocol-api.md#applications) |
| Durable state | SQLite by default, PostgreSQL when the server has a database. [Where the state is kept](deployment.md#where-the-state-is-kept) |
| Limits | Requests, upload size, storage, nodes, jobs and tasks. [Limits](deployment.md#limits) |
| Container image | `ghcr.io/synapseclouddev/synapse` for `linux/amd64` |

## Sandbox

WebAssembly tasks run in Wasmtime with limits of memory, fuel and time, no network, and only `/in` and `/out`. Shell and Docker commands have **no sandbox**: see [Security](security.md).

## Not there

- No scheduled (cron) jobs.
- Files do not pass between the stages of a workflow.
- No iOS app.
- The agent does not install itself as a system service.
