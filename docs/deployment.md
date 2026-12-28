# Deployment

How to run Synapse across several machines, including Windows.

## Topology

One machine runs the server. Any number of machines, including the server's own, run agents.

```mermaid
flowchart LR
    subgraph Server machine
        S[synapse server :7878]
        A0[synapse agent]
    end
    A1[Agent: laptop] --> S
    A2[Agent: Windows desktop] --> S
    A3[Agent: Raspberry Pi] --> S
    A0 --> S
    C[synapse submit] --> S
```

Agents connect to the server, never the other way around. Only the server machine needs to accept inbound connections, on a single TCP port.

## Network requirements

| Requirement | Detail |
|---|---|
| Server port | TCP `7878` by default. Change it with `--bind` |
| Agents to server | Outbound HTTP or HTTPS to the server address, with HTTP/2 where the network passes it |
| Server to agents | Nothing. No inbound ports on agent machines |

Make sure the server machine's firewall allows the port from the other machines.

**macOS:** allow incoming connections for `synapse` when prompted, or in System Settings, Network, Firewall.

**Linux (ufw):**

```bash
sudo ufw allow 7878/tcp
```

**Windows (PowerShell, as administrator):**

```powershell
New-NetFirewallRule -DisplayName "Synapse server" -Direction Inbound -Protocol TCP -LocalPort 7878 -Action Allow
```

Find the server's address with `ipconfig` (Windows), `ifconfig` or `ip addr` (macOS, Linux). Use that address as `--server http://ADDRESS:7878` on the agents.

## Hosted server

A public server runs at `https://server.synapsecloud.dev`:

```bash
synapse agent --server https://server.synapsecloud.dev --token "$JOIN" --name laptop
```

- Use the `https://` address. Plain HTTP is redirected, and the redirect drops the token.
- Agents up to 0.4.0 do not speak HTTPS. Update them before moving them to this address.
- The operator of the server can read what it holds. See [Security](security.md).

## Running as a long-lived process

Synapse does not install itself as a service yet. For now, run it under whatever you already use.

**Linux (systemd), agent example:**

```ini
[Unit]
Description=Synapse agent
After=network-online.target

[Service]
ExecStart=/usr/local/bin/synapse agent --server http://192.168.1.10:7878 --token syn_join_... --name pi --concurrency 2
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

**Windows:** run it in a terminal, or register it with Task Scheduler ("At log on", action `synapse.exe agent ...`).

Passing the token on the command line exposes it in the process list. Prefer the `SYNAPSE_TOKEN` environment variable for anything beyond a quick test.

## Running the server in a container

Every release publishes `ghcr.io/synapseclouddev/synapse:<version>` for `linux/amd64` and `linux/arm64`. The container listens on port `7878` and needs no configuration:

```bash
docker run -d -p 7878:7878 \
  -v synapse-nodes:/home/synapse/.synapse ghcr.io/synapseclouddev/synapse:<version>
```

The image sets `SYNAPSE_STATE=memory`, so jobs and results are lost on a restart. The volume keeps the clusters, their owners and the node keys. Without it, every new container starts with no clusters: create yours again with `synapse token --email EMAIL --token ADMIN_TOKEN`, and the agents come back on their own, revoked ones too. To keep everything in the volume, add `-e SYNAPSE_STATE=/home/synapse/.synapse/synapse.db`. With PostgreSQL the volume is not needed.

`ghcr.io/synapseclouddev/synapse:<version>-server` is a smaller image, less than half the size, for a machine that only runs the server. It takes the same settings and volume. It has no shell and no `synapse agent`: use the image without the suffix to run an agent in a container.

## Where the state is kept

| State | When | What a restart loses |
|---|---|---|
| SQLite file | The default of `synapse server` and of the [desktop app](desktop.md) | The live logs, and the attempts of nodes that do not come back in time |
| PostgreSQL | With `DATABASE_URL` or `--database-url`. It wins over the others | The live logs, and the attempts of nodes that do not come back in time |
| Memory | With `--state memory` or `SYNAPSE_STATE=memory`, as in the container image | Everything except the clusters, their owners and the node keys |

The SQLite file is `~/.synapse/synapse.db`. Change it with `--state FILE` or `SYNAPSE_STATE`. SQLite is part of the binary, so there is nothing to install.

- One server uses a file at a time. A second server on the same machine stops with `another server is using it`: give it another file or `--state memory`.
- While the server runs there is also a `synapse.db-wal` file. To back up the state, stop the server and copy `synapse.db`.
- Keep the file on a local disk, not on a network share.
- The first start with a new file takes the clusters, owners and node keys of `~/.synapse/nodes.json`, so revoked nodes stay out. After that `nodes.json` is not used.
- The space of deleted jobs is used again, but the file does not shrink.
- On macOS and Linux only your user can read the file. It holds what clients send, as described in [Security](security.md).

## Keeping the state in PostgreSQL

Use PostgreSQL when the server has no disk of its own, or when you already operate a database. Give the server its address to keep clusters, node keys, jobs, tasks, modules, inputs and results:

```bash
docker run -d -p 7878:7878 \
  -e DATABASE_URL=postgres://USER:PASSWORD@HOST:5432/DATABASE \
  ghcr.io/synapseclouddev/synapse:<version>
```

- The server creates its tables on startup. Use a database of its own: table names such as `jobs` and `nodes` are generic.
- `~/.synapse/nodes.json` is neither read nor written. Clusters that were only there must be created again with `synapse token --email EMAIL --token ADMIN_TOKEN`. Their agents then enroll on their own, but a node revoked before the change must be revoked again.
- The connection is not encrypted by default. Keep the database on the same private network as the server, or add `?sslmode=require` to the address to use TLS. The server then checks the certificate and the name against the public authorities.
- For a certificate of your own authority, give its PEM file with `--database-ca` or `SYNAPSE_DATABASE_CA`. The server then trusts only that file and always uses TLS.
- `sslmode=prefer`, the default, never uses TLS here. `verify-ca` and `verify-full` are not accepted: `require` already checks both.
- Connect directly, not through a pooler in transaction mode. The server holds a lock on its connection so that no other server uses the state, unless both were told to [share it](#several-servers). During an upgrade the new server waits up to 60 seconds for the old one to stop.
- If the database is unreachable for more than 60 seconds, the server stops with an error. Run it under something that restarts it.
- The database holds what clients send, including commands, environment variables and files. The admin token and the password are never stored. See [Security](security.md).

What happens to running tasks is in [Server restarts](scheduling-and-reliability.md#server-restarts).

## Several servers

By default one server uses a state. Several servers can share one in PostgreSQL, so that the work goes on when one of them stops. Give each server the address by which the others reach it:

```bash
export DATABASE_URL=postgres://USER:PASSWORD@HOST:5432/DATABASE
synapse server --peer-address http://10.0.0.2:7878
```

`SYNAPSE_PEER_ADDRESS` does the same. The address needs a port and is different for each server. Put a load balancer that asks `/ready` in front of them. Any server takes any request.

How it works:

- The clusters are split into 16 parts. Each part belongs to one server, which alone reads and writes it. A server passes a request for another part on to its owner.
- The servers share the parts evenly, also after a server joins or leaves, which takes some seconds. More than 16 servers do not help.
- When a server stops, it saves its changes and the others take its parts at once. When it dies, they take them after about 5 seconds, or about half a minute when its whole machine disappears without closing its connections.
- For the clusters of a part, the move is a [server restart](scheduling-and-reliability.md#server-restarts): running tasks go on, and a request waits up to 15 seconds or gets `503`.

What to know before:

- The servers talk over HTTP without encryption. Use a private network for the peer addresses. A signature with a secret from the database proves that a request comes from another server.
- The clocks of the servers may differ by at most a minute.
- A server opens up to 17 connections to PostgreSQL. Allow for them in `max_connections`.
- The limits for all clusters and those of an address count for each server on its own, not for all together.
- `synapse reset-password` works on the machine of any of the servers.
- The codes that share a session and the links of a password recovery are kept in memory, as always. They end when their part moves.
- A server that hangs without ending keeps its parts. `/ready` tells, so let the orchestrator restart it.

A server without the option, of this or an older version, and servers with it never use the state together: the second kind waits for the first to stop, for up to 60 seconds. To change from one to the other, start the new servers and stop the old ones. The way back is the same, also to the previous version. Between servers that share the state no one waits, so `start-first` works with a health check.

## Health

| Route | Answers | Use it for |
|---|---|---|
| `GET /` | `200` while the process runs | Deciding whether to restart the server |
| `GET /ready` | `200` when the state is free and the database answers, or `503` with the reason | Deciding whether to send requests to it, and alerts |

`synapse health` asks `/ready` and ends with an error when the server is not ready. The container image runs no check on its own. Add one where the container only starts after the last one stopped:

```bash
docker run -d -p 7878:7878 \
  --health-cmd "synapse health" --health-interval 30s --health-timeout 12s \
  --health-start-period 90s --health-retries 5 \
  -v synapse-nodes:/home/synapse/.synapse ghcr.io/synapseclouddev/synapse:<version>
```

The `-server` image has no shell, so its check cannot be a `--health-cmd`. Name the program directly, as in `test: ["CMD", "synapse", "health"]` of a Compose file.

With PostgreSQL and one server, do not add it to an orchestrator that starts the new container before it stops the old one, such as Docker Swarm with `--update-order start-first`. The new server is not ready until the old one stops, and the orchestrator does not stop the old one until the new one is healthy, so the upgrade never ends. Use `--update-order stop-first` with a health check. Docker alone does not restart an unhealthy container, but an orchestrator may.

## Metrics

`GET /metrics` gives the metrics of the server in the Prometheus text format to who sends the token of the operator:

```bash
export SYNAPSE_METRICS_TOKEN=$(openssl rand -hex 32)
synapse server
curl -H "Authorization: Bearer $SYNAPSE_METRICS_TOKEN" http://127.0.0.1:7878/metrics
```

Without `SYNAPSE_METRICS_TOKEN` (or `--metrics-token`, at least 16 characters) the route answers `404`. The tokens of the clusters do not open it. No metric names a cluster, a node or a job.

| Metric | What it tells |
|---|---|
| `synapse_lock_wait_seconds`, `synapse_lock_hold_seconds` | Wait for the lock of a cluster, and how long it is held |
| `synapse_journal_batch_changes`, `synapse_journal_commit_seconds` | Changes saved together, and the time to save them |
| `synapse_journal_waiting_changes`, `synapse_journal_waiting_bytes`, `synapse_journal_oldest_seconds` | Changes that are not saved yet, and the age of the oldest. They grow when the database is slow |
| `synapse_reap_seconds` | Time of one pass that looks for lost nodes and old state |
| `synapse_tasks_pending`, `synapse_tasks_running`, `synapse_oldest_pending_seconds` | The queue, and the longest wait of a task that is ready for a node |
| `synapse_parts` | Parts of the state that this server answers for, only with [several servers](#several-servers). The other metrics then count only those parts |
| `synapse_clusters`, `synapse_nodes`, `synapse_streams` | Clusters, agents and open gRPC streams |
| `synapse_refused_requests_total` | HTTP requests answered with 429, 500, 503 or 507. A refusal inside a gRPC stream is not counted |
| `synapse_dropped_reports_total` | Error reports that were not sent because too many waited |

## Logs

`synapse server` and `synapse agent` print a line for each event with its time and level. Warnings and errors go to the standard error, the rest to the standard output.

| Variable | Default | Meaning |
|---|---|---|
| `SYNAPSE_LOG` | `info` | Lowest level to print: `off`, `error`, `warn`, `info`, `debug` or `trace` |
| `SYNAPSE_LOG_FORMAT` | text | `json` prints one JSON object for each line |

## Error reports

`synapse server` reports to Sentry only when `SENTRY_DSN` names your project: panics, its own stop on an error, requests answered with status 500 and the timing of a part of the requests: 1 in 10, 1 in 2 where files move, and 1 in 1000 where an agent polls. [What is sent](privacy.md)

## Password recovery

An owner who forgot the password asks for a link in the dashboard. The server emails it when these variables are set:

| Variable | Default | Content |
|---|---|---|
| `SYNAPSE_SMTP_HOST` | none | SMTP server. Without it the server sends no email |
| `SYNAPSE_SMTP_PORT` | 587 | 465 uses TLS from the start. Any other port must offer STARTTLS |
| `SYNAPSE_SMTP_USER`, `SYNAPSE_SMTP_PASSWORD` | none | Login of the SMTP server. Set both or none |
| `SYNAPSE_SMTP_FROM` | required | Sender, as in `Synapse <synapse@example.org>` |
| `SYNAPSE_DASHBOARD_URL` | required | Public address of the dashboard, as in `https://synapse.example.org`. The link opens `/reset`, which leads to its page for a new password |

The server does not start when the configuration is incomplete, and never sends over a connection without TLS.

Without SMTP, set the password on the machine of the server:

```bash
synapse reset-password --email you@example.com
docker exec -it CONTAINER synapse reset-password --email you@example.com
```

## Limits

The server works on state held in memory, with or without a database, so it limits what clusters can use. Each option also reads an environment variable.

| Option | Variable | Default | Limits |
|---|---|---|---|
| `--max-upload-mb` | `SYNAPSE_MAX_UPLOAD_MB` | 64 | One module, input or output file |
| `--max-inflight-mb` | `SYNAPSE_MAX_INFLIGHT_MB` | 256 | Requests being received at once. One cluster, or one public address, gets at most half |
| `--max-cluster-mb` | `SYNAPSE_MAX_CLUSTER_MB` | 256 | Stored modules, inputs, results and live logs of one cluster |
| `--max-total-mb` | `SYNAPSE_MAX_TOTAL_MB` | 1024 | The same, for all clusters |
| `--max-cluster-nodes` | `SYNAPSE_MAX_CLUSTER_NODES` | 50 | Connected agents of one cluster |
| `--max-total-nodes` | `SYNAPSE_MAX_TOTAL_NODES` | 2000 | Connected agents of all clusters |
| `--max-cluster-jobs` | `SYNAPSE_MAX_CLUSTER_JOBS` | 100 | Jobs kept for one cluster |
| `--max-cluster-tasks` | `SYNAPSE_MAX_CLUSTER_TASKS` | 2000 | Tasks kept for one cluster |
| `--max-total-tasks` | `SYNAPSE_MAX_TOTAL_TASKS` | 50000 | Tasks kept for all clusters |
| `--max-address-requests` | `SYNAPSE_MAX_ADDRESS_REQUESTS` | 12000 | Requests per minute of one public address. Clients without a known public address share ten times as many for each machine or proxy that connects. 0 for no limit |
| `--max-cluster-requests` | `SYNAPSE_MAX_CLUSTER_REQUESTS` | 60000 | Requests per minute of one cluster, from any address. 0 for no limit |
| `--max-connections` | `SYNAPSE_MAX_CONNECTIONS` | 10000 | Connections open at once. The next ones wait. 0 for no limit |
| `--dashboard-addresses` | `SYNAPSE_DASHBOARD_ADDRESSES` | none | Public addresses of the dashboards that may name their visitor, separated by commas |
| `--retention-hours` | `SYNAPSE_RETENTION_HOURS` | 24 | Age at which finished jobs, unused modules and waiting tasks are dropped |
| `--grace-secs` | `SYNAPSE_GRACE_SECS` | 30 | Time a silent node keeps its tasks after their lease ends |
| `--retry-delay-secs` | `SYNAPSE_RETRY_DELAY_SECS` | 2 | Wait before the second attempt of a failed task. It doubles on each failure |

When the database is slower than the clients, an upload or a new job waits while more than `--max-inflight-mb` of changes are not saved yet, and gets `503` after 30 seconds, or 75 for the output of a task. Agents can always tell that a task goes on or ended.

An upload must arrive at 32 KiB per second or more, after the first 30 seconds. Long lists of arguments, labels or environment variables count for the memory they take, not only for their text.

Limits per address need the address of the client. The server takes it from the connection or, when the connection comes from a private address, from the last entry of `X-Forwarded-For`, which the proxy writes. Requests without a public address count for the machine that connects, with ten times the allowance, and have no other limit per address.

A connection must send its first request within 30 seconds. It is closed after about 10 minutes without another one, or when it takes no data of an answer for 120 seconds.

People behind the [web interface](https://github.com/synapseclouddev/synapse-cloud) reach the server from one address. The interface sends the address of each visitor in `x-synapse-visitor`, and the server believes it only when the request comes from a private address or from one in `--dashboard-addresses`. Set that option when the interface runs outside the private network of the server, and keep the interface behind a proxy: without one a visitor can name any address. On a private network any machine can send this header.

A request over the limit gets `503`, which agents, the CLI and the Python SDK try again. The full minute can be used at once and comes back little by little. Nodes already in the cluster can go on for as much again after the other requests are refused, so that an admin who goes over the limit does not cost them their tasks. An agent waits for work with one request every 25 seconds per task slot, and sends a heartbeat every 10 seconds per running task.

The files of projects that are being sent to agents have a limit of the same size as `--max-inflight-mb`. A download over it waits for its turn.

When a cluster is full, its oldest jobs that finished more than 10 minutes ago are deleted to make room. Plan memory for `--max-total-mb` plus `--max-inflight-mb`. Raise the limits on a private server that handles large files.

### A small machine

The defaults do not fit a machine with 1 GB of memory. These limits keep the server under 512 MB when its storage is full:

```bash
docker run -d --name synapse --restart unless-stopped -p 7878:7878 \
  --memory 512m --log-opt max-size=10m --log-opt max-file=3 \
  -e SYNAPSE_MAX_UPLOAD_MB=16 -e SYNAPSE_MAX_INFLIGHT_MB=32 \
  -e SYNAPSE_MAX_CLUSTER_MB=128 -e SYNAPSE_MAX_TOTAL_MB=128 -e SYNAPSE_MAX_TOTAL_TASKS=5000 \
  -v synapse-nodes:/home/synapse/.synapse ghcr.io/synapseclouddev/synapse:<version>
```

With systemd, set the same variables and `MemoryMax=512M` in the service. A file above `SYNAPSE_MAX_UPLOAD_MB` is refused, and a cluster that is full deletes its old jobs or answers `507`.

## Dashboard

The server has no web interface. For one, run [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud) and set `SYNAPSE_API` to the address of your server, or use the [desktop app](desktop.md). Set `--dashboard-addresses` as in [Limits](#limits) when the dashboard is outside the private network of the server.

## Phones

Android phones join with the app of [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile). See [Android agent](android.md).

## Behind a proxy

The proxy must pass the `Host` header it receives, because agents sign the name they used. If it cannot, give the server that name with `--hosts` or `SYNAPSE_HOSTS`, as in `synapse.example.org` or `192.168.1.10:7878`. Separate several names with commas. With the option set, the server accepts agents only through those names.

### gRPC through a proxy

From release 0.17.0 agents also speak [gRPC](protocol-api.md#grpc) with the server, on the same port. A proxy that does not pass it needs no change: the agent finds out and does the same work over the HTTP API, and tries gRPC again every 10 minutes. The log of the agent says which way it uses.

To pass it, the proxy must:

- Accept HTTP/2 from the agents, which over TLS is the default of most proxies.
- Speak HTTP/2 without TLS (`h2c`) to port 7878 for the paths that begin with `/synapse.v1.Agent/`. The rest stays on HTTP/1.1.
- Keep the name that the agent asked for, as above.
- Let a request last a minute. The agent opens new streams for work and logs after 30 seconds, and a stream ends within 25 seconds of that.

In nginx:

```nginx
location /synapse.v1.Agent/ {
    grpc_pass grpc://127.0.0.1:7878;
    grpc_set_header Host $host;
    grpc_read_timeout 75s;
    grpc_send_timeout 75s;
    client_max_body_size 0;
}
```

In Traefik, with the labels of a container:

```yaml
labels:
  - traefik.http.routers.synapse-grpc.rule=Host(`synapse.example.org`) && PathPrefix(`/synapse.v1.Agent/`)
  - traefik.http.routers.synapse-grpc.service=synapse-grpc
  - traefik.http.services.synapse-grpc.loadbalancer.server.scheme=h2c
  - traefik.http.services.synapse-grpc.loadbalancer.server.port=7878
```

## Machines with only a browser

The server also serves a page at `/join` that turns a browser into a node. It needs no other port. See [Browser worker](browser-worker.md).

## Choosing concurrency

`--concurrency` is the number of tasks an agent runs at the same time, one core each. Leave headroom on machines you also use:

| Machine | Suggested value |
|---|---|
| Dedicated server | Number of physical cores |
| Daily-use laptop | Half the cores |
| Raspberry Pi | 2 to 3 |

Memory also limits it: the server reserves the `memory_mb` limit of each running task and stops at the memory the agent declared. An agent offers all the memory of the machine. Pass `--memory-mb` to keep some for yourself.

## Building for another platform

Build natively on the target machine whenever you can:

```bash
cargo build --release -p synapse-cli
```

The tasks (`.wasm` files) need no rebuilding. They run unchanged on every platform. Only the `synapse` binary is platform specific.

### Updating a Windows agent

An agent up to 0.5.0 runs commands with `cmd`; the POSIX shell came with 0.5.1. Agents do not update themselves. To move one to a newer version:

1. Close the Synapse Agent window. Windows does not replace a program that is running.
2. Run the new [installer](https://github.com/synapseclouddev/synapse/releases) over the old one. Enter the join token again. The agent then runs shell commands, even if the old installation did not allow them.
3. Start the agent. The node keeps its key and its name in the cluster.

From the Windows archive instead, replace `synapse.exe` and keep `busybox.exe` in the same directory. When you build Synapse yourself, copy `packaging/windows/busybox/busybox.exe` beside `synapse.exe`.

`busybox.exe` is [busybox-w32](https://github.com/rmyorston/busybox-w32), a separate program under the GPL version 2. Its licence is installed with it and its source is published with each release. Synapse stays under the Apache License 2.0.

### Cross-compiling to Windows from macOS or Linux

Homebrew no longer provides bottles for Intel Macs, so the simplest route is the prebuilt [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) toolchain with Rust's `x86_64-pc-windows-gnullvm` target.

```bash
rustup target add x86_64-pc-windows-gnullvm

# download and unpack an llvm-mingw release for your host, then:
export PATH="/path/to/llvm-mingw/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export CXX_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang++
export AR_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-ar

cargo build --release --target x86_64-pc-windows-gnullvm -p synapse-cli
```

The result is `target/x86_64-pc-windows-gnullvm/release/synapse.exe`. Copy it to the Windows machine.

The Windows files of a release are built on Windows. A build cross-compiled this way has not been run on a physical Windows machine. Report anything that behaves differently.

### Linux and Raspberry Pi

Build on the device, or use a cross toolchain for `aarch64-unknown-linux-gnu`. On a 64-bit Raspberry Pi OS the Wasmtime JIT is supported.

## Upgrading

Stop the server, replace the binary and start it again. Only the running attempts are interrupted. With the state in memory, queued work and results are discarded, so wait for jobs to finish first. Agents reconnect on their own. Server and agents have a [protocol version](protocol-api.md#versions), and the server refuses an agent of a newer one, so upgrade the server first.

Clusters that the server knows from before owners existed keep working with their admin token. Give them an owner with `synapse token --email EMAIL --token ADMIN_TOKEN`. A token the server never saw needs that command too.

Upgrade the server before the agents. Agents after 0.6.0 sign their requests in a way that servers up to 0.6.0 refuse with `401`. The new server accepts the agents of 0.6.0 and before until 26 January 2027.

## Checklist before real use

- Read [Security](security.md): traffic is not encrypted.
- Create the cluster with `synapse token --email EMAIL` and store the admin token and the password in a password manager.
- Set up [password recovery](#password-recovery).
- Confirm agents appear in `synapse nodes`.
- Run a small job first and check the result.
