# Design decisions

The decisions that shape Synapse, with the reason behind each. Each entry states what was chosen, why, and what it costs.

## Agents pull work; the server never dials in

**Chosen:** every agent opens an outbound HTTP or HTTPS connection and long-polls `/v1/tasks/next`.

**Why:** machines behind home routers, corporate NAT and mobile networks cannot accept inbound connections. A pull model needs no port forwarding, no VPN and no public address on the agent.

**Cost:** latency is bounded by the poll window (25 s) when the queue is empty, and over HTTP the server cannot push cancellation instantly. Heartbeats carry control signals instead.

## Plain HTTP and JSON, not libp2p, NATS or WebRTC

**Chosen:** an axum HTTP server with JSON bodies and raw bytes for modules and files.

**Why:** HTTP passes through every proxy, is trivial to debug with `curl`, and needs no extra infrastructure. Peer-to-peer transports solve discovery and hole punching, which a private cluster with one known server does not need.

**Cost:** the server is a single coordination point. Federation and multi-server setups are not planned.

## gRPC beside HTTP, not in its place

**Chosen:** agents use [gRPC](protocol-api.md#grpc) for work, logs and files, and the HTTP API for the rest and whenever gRPC does not pass. Both call the same code.

**Why:** a stream tells an agent at once that a task was taken back, and one connection carries everything. Browsers, scripts and older agents keep the simple API.

**Cost:** two ways to test, and a proxy that must speak HTTP/2 to the server for the faster one.

## Tasks are WebAssembly modules (WASI preview1)

**Chosen:** a task is a `wasm32-wasip1` module that reads `/in`, writes `/out` and takes arguments.

**Why:** one binary runs on x86, ARM, Windows, Linux and macOS. The sandbox has no ambient authority: no network, no host filesystem beyond two preopened directories, hard memory and CPU limits.

**Cost:** tasks are single-core, and code must compile to WASI. Libraries that need threads, sockets or system calls outside preview1 do not work. See [Writing tasks](writing-tasks.md).

## Wasmtime first

**Chosen:** Wasmtime is the engine of the native agent. A `Runtime` trait with other backends is planned and not written.

**Why:** Wasmtime is Apache-2.0, mature, and supports fuel metering, epoch interruption and memory limits. Wasmi (interpreter, small footprint) and a native runner can be added later for devices where JIT is unavailable or for trusted workloads.

**Cost:** Android is a Tier 3 Wasmtime target. The app uses it without signal handlers, and Wasmi stays the way out if phones show problems.

## The Android app wraps the same agent

**Chosen:** the Rust agent and Wasmtime are built as a native library, and a small Kotlin app decides when they may work. The app uses only the Android framework, with no user interface library.

**Why:** the protocol, the identity and the sandbox stay in one implementation. The rules are plain functions that can be tested without a phone. Pausing inside the running task lets a hot phone stop at once without losing the work.

**Cost:** Wasmtime does not test on Android, and code runs slower with explicit bounds checks. 32-bit phones are not supported.

## The browser worker is plain JavaScript inside the server

**Chosen:** the page at `/join` is a set of JavaScript modules embedded in the binary, with its own WASI preview 1 host. A task runs in one Web Worker, which is ended when the time is over.

**Why:** the page and the API share an address, so there is no cross-origin setup, no build step and nothing to host. Ending the worker stops any loop, and lowering the maximum memory in the module makes the browser enforce the limit.

**Cost:** there are two WASI hosts to keep equal, and fuel is not counted, because the engine of the browser has no such counter.

## Three independent limits per task

**Chosen:** memory cap, fuel budget and wall-clock timeout, all enforced together.

**Why:** each catches a different failure. Fuel stops runaway computation deterministically, the timeout stops tasks blocked inside host calls, and the memory cap stops allocation bombs. Measured behaviour is in [Runtime and sandbox](runtime-and-sandbox.md).

## Leases decide who can finish a task

**Chosen:** a task is leased for 30 s and renewed by heartbeats. A node that stays silent for 30 s more loses the task, which returns to the queue after a wait, until its attempts are used. Only the agent and attempt that hold the lease can send results; others receive `409`.

**Why:** machines vanish without notice. Lease expiry detects loss without trusting node state, and an agent that lost its lease cannot change the result.

**Cost:** tasks must be safe to run more than once, and the work of a dead machine waits a minute so that a short network drop costs nothing. See [Scheduling and reliability](scheduling-and-reliability.md).

## Results are compared one node at a time

**Chosen:** a validated task runs on one node, then on another, and on a third only if the first two differ. The server keeps a digest of each result and the files of the last one. Trusted nodes are checked at random.

**Why:** a task keeps a single lease, so placement, retries and limits work as for any other task. Digests take no storage, and equal digests mean that the last files are the right ones. A node is never told that it is being checked.

**Cost:** one validated task takes at least twice as long. A job of many tasks loses only the extra work, because the nodes stay busy with other tasks.

## The server drives workflows

**Chosen:** a client sends the whole workflow once. The server starts the stages, applies failures and skips, and saves the progress with the rest of its state.

**Why:** a client that drives the stages stops them when a tab closes or a laptop sleeps. In the server, a finished task and the stages it starts are one change, so a restart cannot lose or repeat a stage.

**Cost:** the server knows the dependencies between jobs, and a client needs a server that has these routes.

## State in memory, saved in SQLite or PostgreSQL

**Chosen:** the server works on state held in memory. It also writes every change to a SQLite file, or to PostgreSQL with `DATABASE_URL` set, before answering the request, and reads everything back on startup. `--state memory` turns this off.

**Why:** local use stays one binary with nothing to install and survives a restart, and every mode shares the same scheduler, limits and isolation between clusters. An idle agent is not saved, because it registers again. The agent of a running task is saved with the task, so that a restart does not repeat the work.

**Cost:** the database does not reduce the memory the server needs, and only one server can use a SQLite file at a time.

## Several servers own parts of the state

**Chosen:** with `--peer-address`, several servers share one PostgreSQL. The clusters are split into 16 parts by the first digit of their id, and each part has one owner, which holds a lock of PostgreSQL on the connection that writes. The other servers pass requests on to it.

**Why:** the scheduler stays as it is, in memory and with one writer for each cluster. A server that lost its lock also lost the connection to write, so two servers can never give out the same task. No other service is needed to elect or to coordinate.

**Cost:** a request may travel through two servers, a cluster is never larger than one server, and a part restarts when it moves.

## The token is the cluster

**Chosen:** the client creates a random admin token. The join token is `HMAC-SHA256(admin token)` and the cluster id is a SHA-256 of the join token. The server keeps one separate structure per cluster id.

**Why:** both tokens lead to the cluster by calculation, so agents and scripts need no session. The join token does not reveal the admin token. With separate structures and ids per cluster, a guessed task number can only reach the caller's own data.

**Cost:** a lost admin token cannot be recovered, and a join token cannot be changed without changing the cluster.

## One owner per cluster

**Chosen:** creating a cluster takes an email, unique on the server, and a password. The owner signs in with them and gets a session. Agents still join with the join token alone, and the admin token stays for scripts.

**Why:** people lose tokens. A password can be recovered through the email, or on the machine of the server.

**Cost:** the server now keeps emails, password hashes and the join tokens of clusters with an owner. It refuses a token until its cluster is created.

## One web application

**Chosen:** the website, the documentation and the dashboard are one Next.js application, [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud). The server is an API with no web interface, apart from the browser worker.

**Why:** one address and one build serve people, and the desktop app uses the same screens as a static export.

**Cost:** someone who runs a server alone has no dashboard until they also run this application or the desktop app.

## The mobile apps have their own repository

**Chosen:** the Android app is developed in [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile) and takes the agent from a release tag of `synapse`.

**Why:** app releases and store rules move at another pace than the server.

**Cost:** a change in the agent reaches the phone only after a release and a new tag there.

## Concepts borrowed, code not

**Chosen:** study existing systems for ideas; write the implementation from scratch.

**Why:** some of the most relevant projects use licences that would constrain Synapse (GPL, BSL). Ideas are free to reuse; code is not. See [Research](research.md).
