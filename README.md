<h1 align="center">Synapse</h1>

<p align="center">
  <strong>Turn every idle machine you own into one private compute cluster.</strong><br>
  Old laptops, a Raspberry Pi, a home server, a Windows desktop. One binary, one dashboard, no Docker, no Kubernetes.
</p>

<p align="center">
  <img alt="status" src="https://img.shields.io/badge/status-early%20spike-orange">
  <img alt="rust" src="https://img.shields.io/badge/rust-1.98%2B-black?logo=rust">
  <img alt="runtime" src="https://img.shields.io/badge/runtime-WebAssembly-654ff0?logo=webassembly&logoColor=white">
  <img alt="platforms" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-blue">
</p>

---

## Why Synapse

You already own more compute than you use. A laptop in a drawer, a Mac mini that sleeps all night, a spare server. Today, putting that hardware to work means standing up Kubernetes, shipping container images, opening inbound ports and babysitting a cluster.

Synapse takes the opposite approach:

- **Install one binary** on each machine and point it at your server. That is the whole setup.
- **Tasks are WebAssembly modules.** The same `task.wasm` runs on x86, ARM, macOS, Linux and Windows, with no per-OS builds and no container images.
- **Agents dial out.** Machines behind NAT or a home router join the cluster without a single open inbound port.
- **Every task is sandboxed and capped.** Memory, CPU budget and wall-clock time are enforced by the runtime, and a task only sees the folders you hand it.
- **You stay in control.** Private cluster, your hardware, your data. Nothing leaves your network.

## How it works

```mermaid
flowchart LR
    CLI["synapse submit<br/>CLI · SDK"] --> S[Synapse Server]
    D["Web dashboard"] --> S
    S --- Q[(Task queue<br/>leases · retries)]
    A1["Agent<br/>Mac"] -- long-poll --> S
    A2["Agent<br/>Windows"] -- long-poll --> S
    A3["Agent<br/>Linux / Pi"] -- long-poll --> S
```

1. You submit a job: a `.wasm` module and a set of input files.
2. The server splits it into tasks and queues them.
3. Agents pull work when they have free capacity. A fast machine simply pulls more.
4. Each task runs inside a Wasmtime sandbox with hard resource limits.
5. Results are uploaded, and the first valid result per task wins. Duplicates are discarded.
6. If a machine disappears mid-task, its lease expires and the task goes back to the queue.

## Quick start

Build once (Rust 1.98 or newer):

```bash
cargo build --release -p synapse-cli
```

Build the example task, an image resizer that compiles to WebAssembly:

```bash
rustup target add wasm32-wasip1
cd examples/image-resize
cargo build --release --target wasm32-wasip1
```

**Machine 1.** Start the server and an agent:

```bash
synapse server --bind 0.0.0.0:7878 --token my-secret
synapse agent --server http://127.0.0.1:7878 --token my-secret --name desktop --concurrency 2
```

**Machine 2.** Join the cluster:

```bash
synapse agent --server http://MACHINE_1_IP:7878 --token my-secret --name laptop --concurrency 2
```

**Run a job.** Generate sample images and resize them across both machines:

```bash
synapse gen-images --out ./imgs --count 32
synapse submit --server http://127.0.0.1:7878 --token my-secret \
  --module examples/image-resize/target/wasm32-wasip1/release/image-resize.wasm \
  --input ./imgs --out ./resized --batch 4
```

You get live progress, a per-machine breakdown and the output files:

```text
node                  tasks     avg task
agent-a                   4        855ms
agent-b                   4        835ms

32 files in ./resized, wall 3.29s (9.7 img/s)
```

Open `http://MACHINE_1_IP:7878/` for the live dashboard. It shows every node, its state, running and completed tasks, and each job's progress task by task.

Flags can also be set with the `SYNAPSE_SERVER` and `SYNAPSE_TOKEN` environment variables.

## What you get today

| Capability | Status |
|---|---|
| Single binary: server, agent and CLI | Working |
| Pull-based scheduling with long-poll, no inbound ports | Working |
| Wasmtime sandbox with memory, fuel and timeout limits | Working |
| Task leases, heartbeats and automatic retry (3 attempts) | Working |
| First-result-wins deduplication | Working |
| Node states: online, busy, unknown, lost | Working |
| Live web dashboard | Working |
| macOS, Linux and Windows agents | Working (Windows builds via cross-compile) |

## Good fit

Work that splits into independent pieces:

- Batch image and video processing
- CSV, XML and document pipelines
- Parameter sweeps and independent simulations
- Distributed render jobs
- ETL over many files

Not a fit: tightly coupled workloads such as distributed training of large models, or anything that needs shared memory across tasks. Each task must fit in one machine's memory and runs on a single core.

## Security

Today's build is meant for a **trusted local network**: plain HTTP with a shared token. Each task already runs sandboxed, with no network and read-only access to its own input folder.

On the roadmap before any use beyond your LAN:

- TLS and per-device key pairs instead of a shared token
- Signed modules, verified by the agent before execution
- Optional result verification (replicate on untrusted nodes, compare outputs)
- Device revocation

## Roadmap

- [x] Server, agent, CLI, dashboard
- [x] WebAssembly sandbox with enforced limits
- [x] Leases, heartbeats, retries, deduplication
- [ ] Persistent state (SQLite) and result storage
- [ ] Per-device keys, TLS, signed modules
- [ ] Python SDK with futures: `cluster.map(...)`
- [ ] Optional result validation for untrusted nodes
- [ ] Android agent with battery and thermal controls
- [ ] Browser agent: join the cluster from a web page

## Project layout

```text
crates/
├── runtime/    Wasmtime sandbox with limits
├── protocol/   API types and HTTP client
├── server/     Queue, leases, API and dashboard
├── agent/      Long-poll worker
├── cli/        The `synapse` binary
└── bench/      Local benchmark harness
examples/
└── image-resize/   WebAssembly task (Rust, wasm32-wasip1)
```

Design notes and the research behind the architecture are in [Decisions](docs/decisions.md) and [Research](docs/research.md).

## Status

Synapse is an early spike: the core loop works end to end, but expect rough edges and breaking changes. Feedback and ideas are welcome.

## License

To be decided.
