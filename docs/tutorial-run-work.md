# Tutorial: run work

A command, a test suite in parallel, a WebAssembly job and a workflow.

## Before you start

A running cluster with at least one machine ([First cluster](tutorial-first-cluster.md)), and:

```bash
export SYNAPSE_SERVER=http://192.168.1.10:7878
export SYNAPSE_TOKEN=syn_admin_...
```

Commands run **without a sandbox** unless they name an `image`, and a container is not a full security boundary either.

## 1. Run a command

```bash
synapse run uname -a
synapse run --runs-on linux --memory-mb 512 df -h
synapse run --image python:3.13 python --version
```

`--runs-on` picks a label (`linux`, `windows`, `macos`, `docker`, or your own). `--image` needs Docker on the machine. The command prints the output when the task ends. Every option is in the [CLI reference](cli-reference.md#synapse-run).

## 2. Run a test suite in parallel

Save as `ci.yml` and replace the repository:

```yaml
jobs:
  test:
    image: node:22
    shards: 4
    steps:
      - run: git clone --depth 1 https://github.com/you/web . && npm ci && npx jest --shard=$SYNAPSE_SHARD/$SYNAPSE_SHARDS

  report:
    needs: test
    steps:
      - run: echo all good
```

```bash
synapse workflow ci.yml
```

The four parts run at the same time on whatever machines are free. A runnable example that tests this repository:

```bash
git clone https://github.com/synapseclouddev/synapse
synapse workflow synapse/examples/pipelines/sharded-tests.yml
```

It needs a machine with Docker. With the [MCP server](tutorial-connect-assistant.md), an assistant can split `pytest`, `jest`, `vitest` or `cargo nextest` suites of a local folder with `jobs_test`.

## 3. Run a WebAssembly job

WebAssembly tasks are sandboxed: no network, only their own input and output files.

```bash
git clone https://github.com/synapseclouddev/synapse && cd synapse
rustup target add wasm32-wasip1
cargo build --release --target wasm32-wasip1 --manifest-path examples/image-resize/Cargo.toml

synapse gen-images --out ./imgs --count 32
synapse submit \
  --module examples/image-resize/target/wasm32-wasip1/release/image-resize.wasm \
  --input ./imgs --out ./resized --batch 4
```

The 32 images become 8 tasks, and the results land in `./resized`. To write your own module, see [Writing tasks](writing-tasks.md).

## 4. Run a workflow with files between jobs

```yaml
jobs:
  build:
    artifacts: hello.txt
    steps:
      - run: echo hello > hello.txt

  check:
    needs: build
    files-from: build
    steps:
      - run: cat needs/build/1/hello.txt
```

```bash
synapse workflow --detach files.yml
synapse workflows
synapse workflows <id>
synapse cancel <id>
```

`--detach` prints the id and returns: the server runs the workflow, so your terminal can close. All fields are in [Workflows](workflows.md).

## See what happened

| You want | Command |
|---|---|
| Machines and their state | `synapse nodes` |
| Workflows and their jobs | `synapse workflows`, `synapse workflows <id>` |
| Events of a job and why it waits | `synapse describe <job id>` |
| To stop a workflow or a job | `synapse cancel <id>` |
