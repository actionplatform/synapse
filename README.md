# Synapse: self-hosted distributed computing on your own machines

Synapse turns the computers you already own into a private compute cluster for distributed computing. It is a self-hosted job scheduler written in Rust: one server, lightweight agents on macOS, Linux and Windows, sandboxed WebAssembly tasks, and YAML workflows that run shell commands or Docker containers across machines. No Kubernetes is needed, and Docker is only needed for container jobs.

**[Website](https://actionplatform.github.io/synapse/)** · **[Documentation](https://actionplatform.github.io/synapse/docs/)** · **[Getting started](https://actionplatform.github.io/synapse/docs/getting-started/)** · **[Security](https://actionplatform.github.io/synapse/docs/security/)**

> **Early-stage software (version 0.0.1).** The core loop works, but expect rough edges and breaking changes. Traffic is plain HTTP, so run it only on a network you trust.

## Features

- **One binary.** `synapse` is the server, the agent and the command-line client.
- **Agents dial out.** Machines behind NAT or a home router join without opening inbound ports. Only the server accepts connections.
- **WebAssembly tasks.** The same `.wasm` module (`wasm32-wasip1`) runs on every platform, sandboxed with [Wasmtime](https://wasmtime.dev) under memory, fuel and time limits.
- **Pull-based scheduling.** Agents take work when they have free capacity. Leases and heartbeats requeue a WebAssembly task from a lost machine, for up to 3 attempts.
- **Workflows.** YAML jobs with dependencies (`needs`), machine labels (`runs-on`), memory requirements, container images and shards.
- **Remote shell commands**, only on agents that opt in with `--allow-shell`.
- **Node identity.** Each agent signs its requests with its own Ed25519 key. Keys can be revoked, and a separate join token controls enrollment.
- **Web dashboard**, read-only, showing machines, jobs and tasks.

## How it works

```mermaid
flowchart LR
    CLI["synapse submit · run · workflow"] --> S[Synapse server]
    D["Web dashboard"] --> S
    A1["Agent: macOS"] -- long-poll --> S
    A2["Agent: Windows"] -- long-poll --> S
    A3["Agent: Linux"] -- long-poll --> S
```

The client sends tasks to the server, which queues them. Agents pull tasks, run them and upload the results. The first successful result of a task is kept.

## Quick start

You need Rust 1.98 or newer on each machine that builds the binary.

```bash
git clone https://github.com/actionplatform/synapse.git
cd synapse
cargo install --path crates/cli
```

### 1. Start the server

The admin token submits work and manages nodes. The join token only enrolls agents.

```bash
export ADMIN=$(openssl rand -hex 32)
export JOIN=$(openssl rand -hex 32)

synapse server --bind 0.0.0.0:7878 --token "$ADMIN" --join-token "$JOIN"
```

Without `--join-token`, the admin token is also the join token.

### 2. Add agents

On each machine, with the join token in `JOIN`:

```bash
synapse agent --server http://SERVER_IP:7878 --token "$JOIN" --name laptop --concurrency 2
```

The agent creates its key in `~/.synapse/node.key` on first run.

### 3. Run a WebAssembly job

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

To run your own module, see [Writing tasks](https://actionplatform.github.io/synapse/docs/writing-tasks/). `submit` currently picks up only `.png` files from `--input`.

## Workflows, shell commands and Docker jobs

Shell commands run **outside the WebAssembly sandbox**, with the permissions of the agent's user. Start an agent with `--allow-shell` only on a machine and network you trust. Its token must have at least 24 characters.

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
| Admin token | Required to submit work, read results and revoke nodes |
| Signed agents | Ed25519 signature on every agent request. The join token is sent only when registering |
| Revocation | `synapse revoke KEY_PREFIX` refuses a node, using the `KEY` column of `synapse nodes` |
| WebAssembly sandbox | No network. A task sees only `/in` (read only) and `/out` |

Know the limits before you use it:

- **No TLS.** Tokens and data can be read on the network, and a captured agent request can be replayed for five minutes. Use a trusted network or your own VPN, and never expose the port to the internet. Machine clocks must agree within five minutes.
- **The admin token can run code on your machines**, including shell commands on agents started with `--allow-shell`.
- **A revoked machine that still knows the join token can enroll a new key.** Change the join token as well.
- **Modules are not signed and results are not verified.** Enroll only machines you own and trust.

Read the full [security model and known gaps](https://actionplatform.github.io/synapse/docs/security/).

## Project status and limitations

- The queue, modules, inputs and results live in memory. Restarting the server loses them. Accepted node keys are saved in `~/.synapse/nodes.json`.
- There is no TLS, persistent storage, language SDK or time-based (cron) scheduling.
- The dashboard cannot submit or cancel jobs.
- Agents do not install themselves as services. An NSIS installer script for the Windows agent is in [`packaging/windows`](packaging/windows).

Planned work is in the [roadmap](https://actionplatform.github.io/synapse/docs/roadmap/). Feedback is welcome in [issues](https://github.com/actionplatform/synapse/issues).

## Documentation

| Guide | Content |
|---|---|
| [CLI reference](docs/cli-reference.md) | Commands and options |
| [Deployment](docs/deployment.md) | Firewalls, Windows, cross-compiling |
| [Workflows](docs/workflows.md) | YAML fields, labels, containers, shards |
| [Architecture](docs/architecture.md) | Components and data flow |
| [Runtime and sandbox](docs/runtime-and-sandbox.md) | Wasmtime limits and task outcomes |
| [Protocol and API](docs/protocol-api.md) | HTTP endpoints |
| [Development](docs/development.md) | Repository layout and building |

## License

To be decided. The repository does not contain a license file yet.
