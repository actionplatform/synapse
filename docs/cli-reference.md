# CLI reference

The `synapse` binary has five subcommands. Run `synapse --help` or `synapse <command> --help` for the generated help.

## Common options

Commands that talk to a server share two options:

| Option | Environment variable | Default | Description |
|---|---|---|---|
| `--server` | `SYNAPSE_SERVER` | `http://127.0.0.1:7878` | Server base URL |
| `--token` | `SYNAPSE_TOKEN` | none (required) | Shared secret |

## `synapse server`

Starts the server.

```bash
synapse server --bind 0.0.0.0:7878 --token my-secret
```

| Option | Default | Description |
|---|---|---|
| `--bind` | `0.0.0.0:7878` | Address and port to listen on |
| `--token` | required (`SYNAPSE_TOKEN`) | Shared secret that clients and agents must present |

The server logs agent registrations, completed tasks, failed attempts and discarded duplicates to standard output.

## `synapse agent`

Starts an agent that pulls and runs tasks.

```bash
synapse agent --server http://192.168.1.10:7878 --token my-secret --name laptop --concurrency 2
```

| Option | Default | Description |
|---|---|---|
| `--server` | see above | Server URL |
| `--token` | required | Shared secret |
| `--name` | hostname | Name shown in the dashboard and node list |
| `--concurrency` | `1` | Number of tasks to run in parallel |

The agent detects OS, architecture, CPU count and total memory automatically. Use `--concurrency` to control how much of the machine you give to Synapse; a value of roughly half your core count is a reasonable start for a machine you also use.

The agent runs until you stop it (Ctrl+C).

## `synapse nodes`

Lists registered agents.

```bash
synapse nodes --server http://127.0.0.1:7878 --token my-secret
```

Columns: `ID`, `NAME`, `OS`, `ARCH`, `CPU`, `RAM(MB)`, `STATE`, `RUN` (tasks running now), `DONE` (tasks completed).

## `synapse gen-images`

Generates synthetic PNG files for testing. Does not contact a server.

```bash
synapse gen-images --out ./imgs --count 32
```

| Option | Default | Description |
|---|---|---|
| `--out` | required | Directory to write into (created if missing) |
| `--count` | `32` | Number of images |
| `--width` | `1600` | Image width in pixels |
| `--height` | `1200` | Image height in pixels |

## `synapse submit`

Uploads a module and inputs, runs a job and downloads the results.

```bash
synapse submit --module image-resize.wasm --input ./imgs --out ./resized --batch 4
```

| Option | Default | Description |
|---|---|---|
| `--module` | required | Path to the `.wasm` module |
| `--input` | required | Directory of input files |
| `--out` | required | Directory for downloaded results (created if missing) |
| `--batch` | `4` | Input files per task |
| `--args` | `image-resize /in /out 256` | Command line given to the module, split on whitespace |
| `--memory-mb` | `512` | Memory limit per task |
| `--timeout-secs` | `300` | Wall-clock limit per task |

Behaviour:

1. Uploads the module and prints its short hash.
2. Splits the input files into batches and creates one task per batch.
3. Polls the job every 500 ms and prints progress.
4. Downloads every output of every completed task into `--out`.
5. Prints a per-node summary and the overall throughput.
6. Exits with an error if any task failed.

Current limitation: `submit` only picks up files ending in `.png` from `--input`. The first argument in `--args` is the program name the module sees as `argv[0]`.

## `synapse-bench`

A separate binary (`crates/bench`) for local measurements. It does not use a server.

```bash
synapse-bench run <task.wasm> [--native PATH] [--images N] [--batch N] [--width PX] [--workers 1,2,4,8]
synapse-bench limits <task.wasm>
```

- `run` generates images, runs the task over them at several worker counts and prints wall time, throughput and speedup. With `--native`, it also runs a native build of the same task for comparison.
- `limits` runs the task under tight fuel, time and memory limits and prints each outcome. See [Runtime and sandbox](runtime-and-sandbox.md#measured-behaviour).

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Success |
| non-zero | An error was printed (connection refused, bad token, failed tasks, invalid arguments) |
