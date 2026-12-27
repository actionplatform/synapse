# Getting started

This guide takes you from a fresh checkout to a job running across two machines.

## Requirements

- Rust 1.98 or newer (Wasmtime 52 requires it). Install with [rustup](https://rustup.rs).
- The `wasm32-wasip1` Rust target, to build the example task.
- Machines that can reach each other over TCP (default port `7878`).

## 1. Build

From the repository root:

```bash
cargo build --release -p synapse-cli
```

The binary is `target/release/synapse` (`synapse.exe` on Windows). The first build takes several minutes because it compiles Wasmtime.

Build the example task, an image resizer:

```bash
rustup target add wasm32-wasip1
cd examples/image-resize
cargo build --release --target wasm32-wasip1
```

The module is `examples/image-resize/target/wasm32-wasip1/release/image-resize.wasm`.

## 2. Start the server, create a cluster and add an agent

On the machine that will coordinate the cluster:

```bash
synapse server --bind 0.0.0.0:7878
```

In a second terminal, create a cluster with your email. The command asks for a password of 12 characters or more:

```bash
synapse token --email you@example.com
```

```text
admin token  syn_admin_5b0c...
join token   syn_join_9e41...
```

The email and the password open the cluster in the dashboard. Save the admin token, which gives the command line the same access and is shown once. Machines need only the join token:

```bash
export SYNAPSE_TOKEN=syn_admin_...
export JOIN=syn_join_...
```

Every agent runs shell commands without a sandbox: whoever holds the admin token can run any command on that machine. See [Security](security.md).

Start an agent on the same machine:

```bash
synapse agent --server http://127.0.0.1:7878 --token "$JOIN" --name desktop --concurrency 2
```

The agent prints `registered as a-1` when it connects.

## 3. Add a second machine

On another machine, run an agent that points at the first machine's address:

```bash
synapse agent --server http://MACHINE_1_IP:7878 --token "$JOIN" --name laptop --concurrency 2
```

Check the cluster:

```bash
synapse nodes --server http://127.0.0.1:7878
```

```text
ID     KEY       NAME               OS       ARCH      CPU  RAM(MB)  STATE      RUN  DONE  WRONG
a-1    3f9a1c2b  desktop            macos    x86_64     12    16384  online       0     0      0
a-2    8d41e07a  laptop             windows  x86_64      8     8192  online       0     0      0
```

## 4. Run a job

Generate sample images, then submit them:

```bash
synapse gen-images --out ./imgs --count 32
synapse submit --server http://127.0.0.1:7878 \
  --module examples/image-resize/target/wasm32-wasip1/release/image-resize.wasm \
  --input ./imgs --out ./resized --batch 4
```

`submit` uploads the module and inputs, creates one task per batch of 4 images, waits for the job and downloads the outputs to `./resized`. It finishes with a per-node summary:

```text
node                  tasks     avg task
agent-a                   4        855ms
agent-b                   4        835ms

32 files in ./resized, wall 3.29s (9.7 img/s)
```

## 5. Watch it live

List the machines with `synapse nodes`, and read the progress of the recent jobs from the API:

```bash
curl -H "Authorization: Bearer $SYNAPSE_TOKEN" http://MACHINE_1_IP:7878/v1/jobs
```

See [HTTP API](protocol-api.md#get-v1jobs).

## Shortcuts

Set these once instead of repeating the flags:

| Variable | Replaces |
|---|---|
| `SYNAPSE_SERVER` | `--server` (default `http://127.0.0.1:7878`) |
| `SYNAPSE_TOKEN` | `--token` |

## Next steps

- [Deployment](deployment.md) for firewalls, Windows and cross-compiling
- [Writing tasks](writing-tasks.md) to run your own WebAssembly module
- [Security](security.md) before exposing the server beyond a trusted network
