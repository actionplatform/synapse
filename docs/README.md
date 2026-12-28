# Synapse documentation

Synapse turns idle machines into one private compute cluster. Tasks are shell commands, containers or WebAssembly modules, and agents dial out to the server. WebAssembly tasks run in a resource-capped sandbox. Shell commands run without a sandbox on the machine.

Synapse is early-stage software. These pages describe the code on the `master` branch, which can be ahead of the latest release. Anything not implemented yet is marked **Planned**.

## Start here

| Document | What it covers |
|---|---|
| [Tutorials](tutorials.md) | Step by step: first cluster, machines, work, pipelines, assistants, self-hosting |
| [Troubleshooting](troubleshooting.md) | Problems by symptom |
| [Pipeline examples](https://github.com/synapseclouddev/synapse/tree/master/examples/pipelines) | Runnable CI pipelines, GitHub Actions and Jenkins |
| [Features](features.md) | Everything Synapse does today |
| [Getting started](getting-started.md) | Build, run a server and two agents, submit your first job |
| [Architecture](architecture.md) | Repositories, components, data flow, state model |
| [CLI reference](cli-reference.md) | Every `synapse` command and flag |

## Using Synapse

| Document | What it covers |
|---|---|
| [Deployment](deployment.md) | Multi-machine setup, firewall, Windows, cross-compiling |
| [Android agent](android.md) | Run tasks on a phone under battery, heat and network rules |
| [Desktop app](desktop.md) | Run a server or join a cluster from an app |
| [Browser worker](browser-worker.md) | Join a cluster from a web page |
| [Writing tasks](writing-tasks.md) | The task contract and how to build a WebAssembly task |
| [Python SDK](python-sdk.md) | Submit tasks from Python and read the results as futures |

## Internals

| Document | What it covers |
|---|---|
| [Protocol and API](protocol-api.md) | Every HTTP endpoint, payload and status code |
| [Runtime and sandbox](runtime-and-sandbox.md) | Wasmtime setup, limits, outcomes |
| [Scheduling and reliability](scheduling-and-reliability.md) | Leases, heartbeats, retries, deduplication, node states |
| [Security](security.md) | Current model, known gaps, hardening plan |
| [Privacy](privacy.md) | What the programs report about errors |

## Project

| Document | What it covers |
|---|---|
| [Development](development.md) | Repository layout, building, benchmarking, conventions |
| [Roadmap](roadmap.md) | Phases and what is done |
| [Speed-up across machines](benchmarks.md) | One job on one machine against two, measured |
| [Heavy work](heavy-work.md) | How other programs send projects, split work and get files back |
| [Decisions](decisions.md) | Why the design looks the way it does |
| [Research](research.md) | Projects studied and what was taken from each |
