# Synapse: self-hosted distributed computing on your own machines

Synapse turns the computers you already own into a private compute cluster for distributed computing. It is a self-hosted job scheduler written in Rust: one server that hosts isolated clusters, lightweight agents on macOS, Linux and Windows, sandboxed WebAssembly tasks, and YAML workflows that run shell commands or Docker containers across machines. No Kubernetes is needed, and Docker is only needed for container jobs.

**[Website](https://actionplatform.github.io/synapse/)** · **[Documentation](https://actionplatform.github.io/synapse/docs/)** · **[Getting started](https://actionplatform.github.io/synapse/docs/getting-started/)** · **[Security](https://actionplatform.github.io/synapse/docs/security/)**

> **Early-stage software.** The core loop works, but expect rough edges and breaking changes. Traffic is plain HTTP, so tokens and data can be read on the network.

## Features

- **One binary.** `synapse` is the server, the agent and the command-line client.
- **Isolated clusters.** Anyone with access to a server creates a token and gets a cluster of their own. The server needs no token and keeps no account list.
- **Agents dial out.** Machines behind NAT or a home router join without opening inbound ports. Only the server accepts connections.
- **Android app.** A phone runs WebAssembly tasks under the battery, temperature, network and time rules of its owner.
- **Browser nodes.** Open `/join` on the server and a browser runs small WebAssembly tasks while the page is visible, with nothing to install.
- **WebAssembly tasks.** The same `.wasm` module (`wasm32-wasip1`) runs on every platform, sandboxed with [Wasmtime](https://wasmtime.dev) under memory, fuel and time limits.
- **Pull-based scheduling.** Agents take work when they have free capacity, and only tasks that fit the memory they declare. A task that no node can run is refused when it is submitted. Leases and heartbeats requeue a WebAssembly task from a lost machine, for up to 3 attempts. A machine that drops off for a moment keeps its work, retries wait longer each time, and a task that keeps failing goes to quarantine.
- **Workflows.** YAML jobs with dependencies (`needs`), machine labels (`runs-on`), memory requirements, container images and shards.
- **Remote shell commands**, only on agents that opt in with `--allow-shell`.
- **Live logs.** The output of a running shell or container task can be read while it runs.
- **Node identity.** Each agent signs its requests with its own Ed25519 key. Keys can be revoked, and a join token derived from the admin token controls enrollment.
- **Web dashboard**, read-only, showing machines, jobs and tasks.

## How it works

```mermaid
flowchart LR
    CLI["synapse submit · run · workflow"] --> S[Synapse server]
    D["Web dashboard"] --> S
    A1["Agent: macOS"] -- long-poll --> S
    A2["Agent: Windows"] -- long-poll --> S
    A3["Agent: Linux"] -- long-poll --> S
    A4["Browser page"] -- long-poll --> S
    A5["Android app"] -- long-poll --> S
```

The client sends tasks to the server, which queues them. Agents pull tasks, run them and upload the results. The first successful result of a task is kept.

## Quick start

You need Rust 1.98 or newer on each machine that builds the binary.

```bash
git clone https://github.com/actionplatform/synapse.git
cd synapse
cargo install --path apps/cli
```

### 1. Start the server

```bash
synapse server --bind 0.0.0.0:7878
```

### 2. Create a cluster

```bash
synapse token
```

It prints two tokens. The **admin token** submits work, reads results and manages nodes. It is the only key to the cluster and cannot be recovered, so save it. The **join token** only adds machines. Every admin token is a separate cluster, and it starts to exist on the server when you first use it.

```bash
export ADMIN=syn_admin_...
export JOIN=syn_join_...
```

`synapse join-token --token "$ADMIN"` shows the join token again.

### 3. Add agents

On each machine, with the join token in `JOIN`:

```bash
synapse agent --server http://SERVER_IP:7878 --token "$JOIN" --name laptop --concurrency 2
```

The agent creates its key in `~/.synapse/node.key` on first run.

A phone or a computer with only a browser can join too: open `http://SERVER_IP:7878/join` and paste the join token. See [Browser worker](docs/browser-worker.md). For Android there is also an [app](docs/android.md) that works in the background.

### 4. Run a WebAssembly job

From the repository root, with the admin token in `ADMIN`, build the example image resizer and submit it:

```bash
rustup target add wasm32-wasip1
cargo build --release --target wasm32-wasip1 --manifest-path examples/image-resize/Cargo.toml

export SYNAPSE_SERVER=http://SERVER_IP:7878
export SYNAPSE_TOKEN="$ADMIN"

synapse gen-images --out ./imgs --count 32
synapse submit \
  --module examples/image-resize/target/wasm32-wasip1/release/image-resize.wasm \
  --input ./imgs --out ./resized --batch 4
synapse nodes
```

`submit` shows progress, downloads the results to `./resized` and prints which machine ran what. Open `http://SERVER_IP:7878/` and enter the admin token to see the dashboard.

To run your own module, see [Writing tasks](https://actionplatform.github.io/synapse/docs/writing-tasks/).

## Workflows, shell commands and Docker jobs

Shell commands run **outside the WebAssembly sandbox**, with the permissions of the agent's user. Start an agent with `--allow-shell` only on a machine and network you trust.

```bash
synapse agent --server http://SERVER_IP:7878 --token "$JOIN" --name builder --allow-shell
```

Run one command on one of those agents:

```bash
synapse run uname -a
```

Or describe several jobs in a YAML file:

```yaml
jobs:
  test:
    image: node:22
    shards: 4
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

Jobs with `image` run in Docker, on agents where `docker version` works. Each job starts in an empty temporary directory, files do not pass between jobs, and failed shell jobs are not retried. All fields are in the [workflow documentation](https://actionplatform.github.io/synapse/docs/workflows/).

## Use cases

- Batch image processing across several computers
- Your own WebAssembly programs over batches of input files
- Splitting a test suite into shards on spare machines
- Running builds and Docker commands on another computer from your terminal
- A small private cluster from a home server, laptops and desktops

It does not fit tightly coupled workloads that need shared memory or communication between tasks, such as distributed model training.

## Security

| Protection | Detail |
|---|---|
| Isolated clusters | Nodes, jobs, files, modules and revocations belong to one cluster. A token never reaches another one |
| Admin token | Required to submit work, read results and revoke nodes |
| Task access | An agent only reads and writes the tasks it is running |
| Signed agents | Ed25519 signature on every agent request. The join token is sent only when registering |
| Revocation | `synapse revoke KEY_PREFIX` refuses a node, using the `KEY` column of `synapse nodes` |
| WebAssembly sandbox | No network. A task sees only `/in` (read only) and `/out` |

Know the limits before you use it:

- **No TLS.** Tokens and data can be read on the network, and a captured agent request can be replayed for five minutes. Whoever captures the admin token controls the cluster. Use a trusted network, your own VPN or a proxy that adds TLS, and send nothing sensitive through a public server. The operator of a server can read the data it holds. Machine clocks must agree within five minutes.
- **The admin token can run code on your machines**, including shell commands on agents started with `--allow-shell`.
- **A revoked machine that still knows the join token can enroll a new key.** The join token is fixed for each admin token, so move to a new cluster to shut that machine out.
- **Modules are not signed and results are not verified.** Enroll only machines you own and trust.

Read the full [security model and known gaps](https://actionplatform.github.io/synapse/docs/security/).

## Project status and limitations

- Results are temporary. Finished jobs are deleted after 24 hours by default, or earlier when a cluster runs out of space.
- By default the queue, modules, inputs and results live in memory, and restarting the server loses them. Set `DATABASE_URL` to [keep them in PostgreSQL](docs/deployment.md#keeping-the-state-in-postgresql).
- There is no TLS or time-based (cron) scheduling.
- The dashboard cannot submit or cancel jobs.
- Agents do not install themselves as services. An NSIS installer script for the Windows agent is in [`packaging/windows`](packaging/windows).

Planned work is in the [roadmap](https://actionplatform.github.io/synapse/docs/roadmap/). Feedback is welcome in [issues](https://github.com/actionplatform/synapse/issues).

## Documentation

| Guide | Content |
|---|---|
| [CLI reference](docs/cli-reference.md) | Commands and options |
| [Deployment](docs/deployment.md) | Firewalls, Windows, cross-compiling |
| [Android agent](docs/android.md) | The app, its rules and how to build it |
| [Browser worker](docs/browser-worker.md) | Joining from a web page |
| [Workflows](docs/workflows.md) | YAML fields, labels, containers, shards |
| [Architecture](docs/architecture.md) | Components and data flow |
| [Runtime and sandbox](docs/runtime-and-sandbox.md) | Wasmtime limits and task outcomes |
| [Protocol and API](docs/protocol-api.md) | HTTP endpoints |
| [Development](docs/development.md) | Repository layout and building |

## License

Synapse is licensed under the [Apache License 2.0](LICENSE).
