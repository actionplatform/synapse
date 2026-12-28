# Development

## Repository layout

```text
.
├── Cargo.toml              Workspace
├── server/                 API, state on disk and browser worker (axum)
├── client/
│   ├── agent/              Long-poll worker
│   ├── runtime/            Wasmtime sandbox with limits
│   ├── cli/                The `synapse` binary
│   ├── desktop/            Desktop app (Tauri, separate workspace)
│   └── bench/              Local benchmark harness (`synapse-bench`)
├── shared/
│   ├── core/               Rules, one folder per feature
│   ├── link/               gRPC between agent and server
│   └── protocol/           API types and blocking HTTP client
├── sdk/
│   └── python/             Python SDK
├── examples/
│   ├── image-resize/       WebAssembly task (separate workspace)
│   └── pipelines/          Example pipelines
├── packaging/              Windows installer
├── docs/                   This documentation
└── README.md
```

The web dashboard and the website are in [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud), the MCP server in [synapse-mcp](https://github.com/synapseclouddev/synapse-mcp) and the mobile apps in [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile). The Android app uses `synapse-agent` from a release tag of this repository, so a change to `Config` or `Control` reaches it when its tag is raised.

`shared/core` holds the rules, one folder per feature. The server, the agent, the CLI and the desktop app take input, call it and show the answer:

| Folder of `shared/core/src` | Rules |
|---|---|
| `nodes` | Who may join, placement, reputation, machine limits, tools to install |
| `jobs` | Queue, leases, retries, results, logs and history |
| `workflows` | Order of the stages, start of each stage, cancel and cleanup |
| `artifacts` | Modules, files, what passes between tasks, patches |
| `accounts` | Owners, passwords, sessions, applications, rate limits |
| `translation` | Synapse, GitHub Actions and Jenkins files into stages |
| `state` | The clusters in memory, which the features above read and change |

A feature uses another one only through what its `mod.rs` exports. `translation` answers `POST /v1/workflows/translate`, which the dashboard, the desktop app and the MCP server call, and the CLI uses it directly.

## Releases

The server and the clients are released apart: tags `vX.Y.Z` for the server and its image, and `client/vX.Y.Z` for the command line, the installers and the desktop app. The workflows that build release files and images are started by hand, on an existing tag. A client workflow started for a version that only the server has ends successfully, with a notice and no files.

### Crates and dependencies

```mermaid
flowchart TD
    cli[synapse-cli] --> server[synapse-server]
    cli --> agent[synapse-agent]
    cli --> protocol[synapse-protocol]
    server --> link[synapse-link]
    agent --> link
    link --> protocol
    server --> protocol
    server --> core[synapse-core]
    agent --> core
    cli --> core
    core --> protocol
    agent --> protocol
    agent --> runtime[synapse-runtime]
    bench[synapse-bench] --> runtime
```

| Crate | Notable dependencies |
|---|---|
| `synapse-runtime` | `wasmtime`, `wasmtime-wasi` |
| `synapse-protocol` | `reqwest` (blocking, with rustls), `serde` |
| `synapse-link` | `tonic`, `prost`. `protox` reads the `.proto` file, so no `protoc` is needed |
| `synapse-server` | `axum`, `tokio`, `sha2` |
| `synapse-core` | `saphyr-parser`, `argon2`, `reqwest` |
| `synapse-agent` | `sysinfo`, `reqwest` through protocol |
| `synapse-cli` | `clap`, `image` (for `gen-images`) |

The example task is excluded from the workspace and built separately for `wasm32-wasip1`.

## Building

```bash
cargo build --release              # everything
cargo build --release -p synapse-cli
cargo build --release -p synapse-cli --no-default-features --features server   # no agent
cargo check -p synapse-runtime     # fast type check of one crate
```

Build the example task:

```bash
cd examples/image-resize
cargo build --release --target wasm32-wasip1    # WebAssembly
cargo build --release                           # native, for benchmark baselines
```

The first build of the workspace takes about 10 minutes because of Wasmtime. Incremental builds of the server, agent and CLI take well under a minute.

## Running locally

```bash
synapse server --bind 127.0.0.1:7878 &
export SYNAPSE_TOKEN=$(SYNAPSE_PASSWORD='a password for tests' synapse token --email dev@example.com | sed -n 's/^admin token *//p')
export JOIN=$(synapse join-token)
synapse agent --server http://127.0.0.1:7878 --token "$JOIN" --name a --concurrency 2 &
synapse agent --server http://127.0.0.1:7878 --token "$JOIN" --name b --concurrency 2 &
synapse gen-images --out /tmp/imgs --count 32
synapse submit --server http://127.0.0.1:7878 \
  --module examples/image-resize/target/wasm32-wasip1/release/image-resize.wasm \
  --input /tmp/imgs --out /tmp/out --batch 4
```

Two agents on one machine are enough to exercise scheduling and leases.

## Benchmarking

`synapse-bench` measures the runtime without a server:

```bash
synapse-bench limits <task.wasm>
synapse-bench runtime --json
synapse-bench run <task.wasm> --native examples/image-resize/target/release/image-resize \
  --images 64 --batch 4 --workers 1,2,4,8
```

`run` reports wall time, images per second and speedup for the WebAssembly build and, if given, a native build of the same task. Use it to see how much of the cost is the sandbox and how well work scales across workers on one machine.

## Testing failure handling by hand

- **Lease expiry:** start a job with a long task, kill one agent with `kill -9`, and watch the task return to `pending` after about 60 seconds and finish on the other agent.
- **Grace window:** suspend an agent with `kill -STOP` for 40 seconds and resume it with `kill -CONT`. The task finishes in its first attempt.
- **Server restart:** stop and restart the server while agents run. Idle agents re-register on their next poll, and a running task ends once. The jobs are still there, unless the server runs with `--state memory`.
- **Limits:** run `synapse-bench limits` to see fuel, time and memory enforcement.

## Conventions

- Rust edition 2021. A pull request must pass `cargo fmt --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- Code should be readable without comments. Put reasons and history in commit messages and pull requests instead.
- Separate logical blocks inside a function with blank lines: before and after `if`, `for`, `while`, `match`, and before a final `return` in a body of three or more statements.
- Keep shared types in `synapse-protocol`. The server and the clients must agree on them.
- Do not hold a mutex guard across an `.await` in the server.

## Where to add things

| Task | Where |
|---|---|
| New API endpoint | Route in `server/src/routes.rs`, handler in the module of its subject, rule in the feature of `shared/core/src`, client method and types in `shared/protocol/src/lib.rs` |
| New CLI command | `Command` enum and function in `client/cli/src/main.rs` |
| New sandbox limit | `Limits`, `TaskSpec` and `Runtime::run` in `client/runtime/src/lib.rs`, plus `LimitsSpec` in the protocol |
| Browser worker | `server/src/worker/`. List new files in `server/src/worker.rs` |
| Agent behaviour | `client/agent/src/lib.rs` |

## Tests

```bash
cargo test --workspace
```

The tests in `server/tests` run a real server and speak to it as clients and agents. Leases, waits and quarantine are tested in `shared/core/src/state/tests.rs`. Set `SYNAPSE_TEST_DATABASE_URL` to a PostgreSQL address to run the same tests against PostgreSQL. Without it, the tests that restart the server use SQLite and the others keep the state in memory. The [Python SDK](python-sdk.md) has its own tests, which run real agents.

The browser worker is tested with Node 24, without a browser. The tests compile a small task with `rustc`, run it under every limit, and join a real server:

```bash
cargo build -p synapse-cli
SYNAPSE_BIN=target/debug/synapse node --test server/tests/worker/*.test.mjs
```

The page itself (`index.html` and `page.js`) has no automated test. After changing it, open `/join` and run a job.
