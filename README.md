<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/logo-dark.svg">
  <img src=".github/assets/logo-light.svg" alt="Synapse logo" width="112" height="112">
</picture>

# Synapse

**Self-hosted distributed computing on the computers you already own.**

Synapse is an open source compute cluster and job scheduler. One Rust binary runs shell, Docker and WebAssembly jobs across macOS, Linux and Windows. No Kubernetes.

[![Tests](https://github.com/synapseclouddev/synapse/actions/workflows/tests.yml/badge.svg?branch=master)](https://github.com/synapseclouddev/synapse/actions/workflows/tests.yml)
[![Latest release](https://img.shields.io/github/v/release/synapseclouddev/synapse?filter=v*)](https://github.com/synapseclouddev/synapse/releases)
[![License](https://img.shields.io/github/license/synapseclouddev/synapse)](LICENSE)

[Website](https://app.synapsecloud.dev) · [Documentation](https://app.synapsecloud.dev/docs) · [Quick start](#quick-start) · [Pipeline examples](#pipeline-examples) · [Use cases](#use-cases) · [Security](#security) · [Roadmap](docs/roadmap.md)

</div>

---

## Why Synapse

Your laptop is at 100% while a desktop, a mini PC and an old notebook sit idle in the same house or office. Putting them to work usually means SSH scripts that break when a machine goes to sleep, or a cluster platform that needs more care than the job itself.

Synapse is the middle ground:

- **Start one server, then one command per machine.** No control plane to assemble. Your account lives on your own server.
- **Machines come and go.** Agents only make outbound connections, so they work behind NAT, and work from a lost machine is handed to another one.
- **Portable, sandboxed tasks.** Compile once to WebAssembly and run the same file on every operating system, with no network and no access to the machine's files.

> [!NOTE]
> Synapse is early-stage software. The core loop works, but expect rough edges and breaking changes. Read [Security](#security) and [Current limits](#current-limits) before you rely on it.

## Quick start

### 1. Install

New here? Follow the [tutorials](docs/tutorials.md).

You need [Rust](https://rustup.rs) 1.98 or newer. The first build takes several minutes.

```bash
cargo install --locked --git https://github.com/synapseclouddev/synapse synapse-cli
```

On Windows, the [agent installer](https://github.com/synapseclouddev/synapse/releases) needs no Rust. Its screens are in Portuguese for now. On macOS, the [releases](https://github.com/synapseclouddev/synapse/releases) carry `synapse-macos-aarch64.tar.gz` for Apple silicon and `synapse-macos-x86_64.tar.gz` for Intel.

### 2. Start a server and create your cluster

```bash
synapse server --bind 0.0.0.0:7878
```

In another terminal, create the cluster with your email. The command asks for a password:

```bash
synapse token --email you@example.com
```

| Credential | Use |
|---|---|
| **Email and password** | Sign the owner in to the dashboard, the desktop app and `synapse login`. A server accepts each email once |
| **Admin** `syn_admin_...` | The same access for scripts and the command line. It is shown once, so save it |
| **Join** `syn_join_...` | Only adds machines. Agents need nothing else |

### 3. Add machines

Run this on each one, including the server if you want it to work too:

```bash
synapse agent --server http://SERVER_IP:7878 --token syn_join_...
```

**Every agent runs shell commands.** Whoever holds the admin token can run any command on that machine, without a sandbox.

### 4. Send work

```bash
export SYNAPSE_SERVER=http://SERVER_IP:7878
export SYNAPSE_TOKEN=syn_admin_...

synapse nodes
synapse run uname -a
```

The command runs on a free machine and its output comes back to your terminal. Next: [run a WebAssembly job](docs/getting-started.md).

The server is an API only and serves no web interface. The [dashboard](https://github.com/synapseclouddev/synapse-cloud) is a separate app that talks to it. Follow jobs with [`GET /v1/jobs`](docs/protocol-api.md).

<details>
<summary><b>Run the server with Docker</b></summary>

<br>

Each release publishes an image for `linux/amd64`:

```bash
docker run -d -p 7878:7878 \
  -v synapse-nodes:/home/synapse/.synapse \
  ghcr.io/synapseclouddev/synapse:0.21.0
```

Use the same version for the server and the agents. The container keeps jobs and results in memory. To keep them across restarts, [choose a file or PostgreSQL](docs/deployment.md#where-the-state-is-kept).

</details>

<details>
<summary><b>Use the hosted server</b></summary>

<br>

A public server runs at `https://server.synapsecloud.dev`. Pass that `https://` address to `--server`. It needs a client newer than release 0.4.0, which speaks plain HTTP only. See [Hosted server](docs/deployment.md#hosted-server).

</details>

## Pipeline examples

[`examples/pipelines`](examples/pipelines) has pipelines you can run as they are: sharded tests, version and operating system matrices, a web build, a Docker image and a build, test and package chain. It also shows how to call Synapse from [GitHub Actions](examples/pipelines/github-actions/synapse.yml) and [Jenkins](examples/pipelines/jenkins/Jenkinsfile).

```bash
synapse workflow examples/pipelines/sharded-tests.yml
```

## Use cases

### Process a folder of files on every machine

`submit` splits the inputs into batches, spreads them over the cluster and downloads the results. This example resizes images. It needs a clone of this repository and `rustup target add wasm32-wasip1`:

```bash
cargo build --release --target wasm32-wasip1 --manifest-path examples/image-resize/Cargo.toml

synapse gen-images --out ./imgs --count 32
synapse submit \
  --module examples/image-resize/target/wasm32-wasip1/release/image-resize.wasm \
  --input ./imgs --out ./resized --batch 4
```

A task is a normal program that reads `/in` and writes `/out`. See [Writing tasks](docs/writing-tasks.md).

### Split a slow test suite over spare computers

```yaml
jobs:
  test:
    image: node:22
    shards: 4
    memory: 2g
    steps:
      - run: git clone --depth 1 https://github.com/you/web . && npm ci
      - run: npx jest --shard=$SYNAPSE_SHARD/$SYNAPSE_SHARDS

  report:
    needs: test
    steps:
      - run: echo all good
```

```bash
synapse workflow ci.yml
```

`synapse workflow` also reads GitHub Actions workflows and declarative Jenkinsfiles. Jobs with `image` run in Docker, on agents that have it. Use `runs-on: windows`, `macos`, `linux` or a label of your own to choose the machine. See [Workflows](docs/workflows.md).

### Send work from Python

```bash
pip install "git+https://github.com/synapseclouddev/synapse#subdirectory=sdk/python"
```

```python
from synapse import Cluster

cluster = Cluster()

job = cluster.map(
    "image-resize.wasm",
    ["a.png", "b.png", "c.png"],
    args=["/in", "/out", "256"],
    memory="256MB",
    retries=3,
)

for future in job.as_completed(timeout=600):
    print(future.result().outputs.keys())
```

`Cluster()` reads `SYNAPSE_SERVER` and `SYNAPSE_TOKEN`. The SDK needs Python 3.9 or newer and has no dependencies. It sends WebAssembly modules and commands, not Python functions. See [Python SDK](docs/python-sdk.md).

## Features

The dashboard and browser screens come from a demo cluster. The phone and desktop images are mockups from the [website](https://app.synapsecloud.dev).

<table>
<tr>
<td width="40%" valign="middle">

### Your machines, one cluster

macOS, Linux and Windows run the same binary. Agents only make outbound connections, so they work behind NAT. Each machine shows its CPU, memory, disk and running tasks, and can be drained or revoked.

[Deployment →](docs/deployment.md) · [Android →](docs/android.md) · [Browser →](docs/browser-worker.md)

</td>
<td width="60%">
  <a href=".github/assets/features/nodes.png"><img src=".github/assets/features/nodes.png" alt="Nodes page of the dashboard with three busy machines" width="100%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### Run it elsewhere

Send a shell command, a container or a WebAssembly module from the terminal or the dashboard. Reserve CPU and memory, or choose machines by label and installed tool.

[CLI reference →](docs/cli-reference.md#synapse-run) · [Writing tasks →](docs/writing-tasks.md)

</td>
<td width="60%">
  <a href=".github/assets/features/run.png"><img src=".github/assets/features/run.png" alt="Run page of the dashboard with a command form and the available nodes" width="100%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### Workflows you already have

YAML jobs with dependencies, shards, matrices and files between jobs. GitHub Actions workflows and declarative Jenkinsfiles run too.

[Workflows →](docs/workflows.md) · [Examples →](examples/pipelines)

</td>
<td width="60%">
  <a href=".github/assets/features/workflows.png"><img src=".github/assets/features/workflows.png" alt="Workflows page of the dashboard with a YAML editor and the graph of its jobs" width="100%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### Follow every job

State, shards, duration and logs of each job, with filters. Short disconnections lose nothing, and the tasks of a lost machine move to another one.

[Scheduling and reliability →](docs/scheduling-and-reliability.md) · [HTTP API →](docs/protocol-api.md#job-history)

</td>
<td width="60%">
  <a href=".github/assets/features/jobs.png"><img src=".github/assets/features/jobs.png" alt="Jobs page of the dashboard with running and finished jobs" width="100%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### From any terminal

Run a command, list the machines and follow a workflow with one binary, on macOS, Linux and Windows.

[CLI reference →](docs/cli-reference.md)

</td>
<td width="60%" align="center">
  <a href=".github/assets/features/terminal.svg"><img src=".github/assets/features/terminal.svg" alt="Terminal running a command, listing the nodes and running a workflow" width="100%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### On a phone

An Android app runs WebAssembly tasks under rules about charging, network, screen, battery and temperature.

[Android agent →](docs/android.md)

</td>
<td width="60%" align="center">
  <a href=".github/assets/features/android.gif"><img src=".github/assets/features/android.gif" alt="Mockup of the Android app running a task" width="45%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### On the desktop

An app for Linux and Windows runs a server or joins a cluster, with the dashboard in a window. On macOS, build it from source.

[Desktop app →](docs/desktop.md)

</td>
<td width="60%" align="center">
  <a href=".github/assets/features/desktop.gif"><img src=".github/assets/features/desktop.gif" alt="Mockup of the desktop app running a server" width="100%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### In a browser tab

Open `/join` on your server and the tab runs WebAssembly tasks while it is visible.

[Browser worker →](docs/browser-worker.md)

</td>
<td width="60%" align="center">
  <a href=".github/assets/features/browser.png"><img src=".github/assets/features/browser.png" alt="Browser page joined to a cluster with completed tasks" width="70%"></a>
</td>
</tr>
<tr>
<td width="40%" valign="middle">

### From an assistant

The MCP server lets an MCP client run work on your machines, on your computer or hosted.

[synapse-mcp →](https://github.com/synapseclouddev/synapse-mcp)

</td>
<td width="60%" align="center">
  <a href=".github/assets/features/mcp.svg"><img src=".github/assets/features/mcp.svg" alt="An MCP client running a command on a Linux machine" width="100%"></a>
</td>
</tr>
</table>

**Also included**

| | |
|---|---|
| **WebAssembly sandbox** | No network and no access to the machine, with memory, instruction and time limits. [Docs](docs/runtime-and-sandbox.md) |
| **Result validation** | Two machines compare their files, and a third decides. [Docs](docs/scheduling-and-reliability.md#validating-results) |
| **Durable state** | SQLite by default, or [PostgreSQL](docs/deployment.md#where-the-state-is-kept) |
| **Isolated clusters** | One server holds many clusters, and each admin token sees only its own |
| **Python SDK** | Futures, retries and resource limits. [Docs](docs/python-sdk.md) |

Every feature, with the release that added it, is in [Features](docs/features.md).

## How it works

```mermaid
flowchart LR
    CLI["CLI"] -- "send work" --> S
    WF["YAML workflow"] -- "send work" --> S
    PY["Python SDK"] -- "send work" --> S
    S["Synapse server<br/>queue, leases, results"]
    A1["Agent on macOS"] -- "pull tasks" --> S
    A2["Agent on Linux"] -- "pull tasks" --> S
    A3["Agent on Windows"] -- "pull tasks" --> S
    A4["Browser page"] -- "pull tasks" --> S
    A5["Android app"] -- "pull tasks" --> S
```

1. A client sends tasks and the server queues them.
2. Agents ask for work when they have free capacity, so a fast machine does more and a busy one is left alone.
3. Each task is leased to one agent, which renews the lease while it works. If the agent disappears for about a minute, the task is released.
4. Results go back to the server, and the client downloads them.

The server never connects to an agent. Details are in [Architecture](docs/architecture.md) and [Scheduling and reliability](docs/scheduling-and-reliability.md).

## Security

**What protects you**

- WebAssembly tasks have no network and see only their own `/in` (read only) and `/out`.
- Each agent signs its requests with its own Ed25519 key, and `synapse revoke` shuts a machine out.
- Agents need only the join token.

**What you should know**

- **The server has no TLS of its own.** At an `http://` address, tokens and data can be read on the network. Use a trusted network or a VPN.
- **The admin token and the password of the owner can run code on your machines.** On every machine running `synapse agent`, commands run outside the sandbox with the permissions of the agent's user. There is no option to turn this off.
- **The owner can install tools of a fixed list on your machines.** This is allowed by default; `--no-remote-install` or the setting of the desktop app [turns it off](docs/security.md#remote-installation-of-tools).
- **The operator of a server can read the data it holds.** Run your own for anything sensitive.
- **Modules are not signed, and results are verified only with `--validate`.** Two machines that lie together still pass. Enroll only machines you trust.
- **A revoked machine that still has the join token can enroll again** with a new key. To shut it out for good, move to a new cluster.

Read the full [security model and known gaps](docs/security.md).

Official releases report panics and crashes to Sentry, without commands, logs, files, tokens or anything that identifies you. `SYNAPSE_TELEMETRY=0` turns it off; builds from source send nothing. [What is sent](docs/privacy.md)

## Current limits

- The container keeps its state in memory by default, so a restart loses the queue and the results. [Both can be kept](docs/deployment.md#where-the-state-is-kept).
- The server is storage for work in progress, not an archive: finished jobs are deleted after 24 hours by default, and files are limited to 64 MB each. [Both can be changed](docs/deployment.md#limits).
- Files pass between workflow jobs only with [`artifacts` and `files-from`](docs/workflows.md#files-between-jobs), and failed shell or Docker jobs are retried only when they ask for it.
- There is no cron scheduling.
- Agents do not install themselves as system services.
- The speed-up across machines was measured on two phones only: 1.2 to 2.0 times for a job that computes, and no consistent gain for one that mostly moves files. See [Speed-up across machines](docs/benchmarks.md).

Synapse is not made for tightly coupled work, such as distributed model training, where tasks share memory or talk to each other.

## Documentation

| Start | Build | Understand |
|---|---|---|
| [Tutorials](docs/tutorials.md) | | |
| [Features](docs/features.md) | | |
| [Getting started](docs/getting-started.md) | [Writing tasks](docs/writing-tasks.md) | [Architecture](docs/architecture.md) |
| [CLI reference](docs/cli-reference.md) | [Workflows](docs/workflows.md) | [Runtime and sandbox](docs/runtime-and-sandbox.md) |
| [Deployment](docs/deployment.md) | [Python SDK](docs/python-sdk.md) | [Scheduling and reliability](docs/scheduling-and-reliability.md) |
| [Browser worker](docs/browser-worker.md) | [HTTP API](docs/protocol-api.md) | [Security](docs/security.md) |
| [Android agent](docs/android.md) | [Development](docs/development.md) | [Roadmap](docs/roadmap.md) |
| [Desktop app](docs/desktop.md) | [Troubleshooting](docs/troubleshooting.md) | |

## Related projects

- [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud): web dashboard for Synapse clusters, with nodes, jobs, workflows and live logs in the browser, and the source of the website.
- [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile): the Android app. iOS is not implemented.
- [synapse-mcp](https://github.com/synapseclouddev/synapse-mcp): Model Context Protocol (MCP) server and Python library that let an assistant run jobs on your own machines.

## Contributing

Bug reports, questions and ideas are welcome in [issues](https://github.com/synapseclouddev/synapse/issues). To build and test the project, see [Development](docs/development.md).

If Synapse gives your idle machines something to do, a star helps other people find it.

## License

[Apache License 2.0](LICENSE)
