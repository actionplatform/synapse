# CLI reference

The `synapse` binary has these subcommands. Run `synapse --help` or `synapse <command> --help` for the generated help.

## Common options

Commands that talk to a server share two options:

| Option | Environment variable | Default | Description |
|---|---|---|---|
| `--server` | `SYNAPSE_SERVER` | `http://127.0.0.1:7878` | Server base URL |
| `--token` | `SYNAPSE_TOKEN` | none (required) | Admin token or session. For `synapse agent`, the join token |

## `synapse server`

Starts the server. It needs no token: each cluster brings its own. It sends [recovery emails](deployment.md#password-recovery) when the environment has an SMTP server.

```bash
synapse server --bind 0.0.0.0:7878
```

| Option | Default | Description |
|---|---|---|
| `--bind` | `0.0.0.0:7878` | Address and port to listen on |
| `--nodes-file` | `~/.synapse/nodes.json` | Where accepted and revoked node keys are kept with `--state memory`. A new SQLite file starts with the keys of this file. Not used with PostgreSQL. Also `SYNAPSE_NODES_FILE` |
| `--state` | `~/.synapse/synapse.db` | SQLite file that [keeps the state](deployment.md#where-the-state-is-kept), or `memory` to lose it when the server ends. Also `SYNAPSE_STATE`. For a file called `memory`, write `./memory` |
| `--database-url` | none | PostgreSQL address that [keeps the state](deployment.md#keeping-the-state-in-postgresql) instead of the SQLite file. It wins over `--state`. Prefer the `DATABASE_URL` environment variable, because options are visible in the process list. |
| `--database-ca` | none | PEM file with the certificates to trust for [PostgreSQL over TLS](deployment.md#keeping-the-state-in-postgresql). Also `SYNAPSE_DATABASE_CA` |
| `--hosts` | none | Names by which agents reach the server, separated by commas. Also `SYNAPSE_HOSTS`. See [Behind a proxy](deployment.md#behind-a-proxy) |
| `--peer-address` | none | Where the other servers of the same PostgreSQL state reach this one, such as `http://10.0.0.2:7878`. With it [several servers](deployment.md#several-servers) share the state. Also `SYNAPSE_PEER_ADDRESS` |
| `--metrics-token` | none | Token of at least 16 characters that opens the [metrics](deployment.md#metrics). Prefer `SYNAPSE_METRICS_TOKEN`, because options are visible in the process list |

The options that limit what a cluster can use are in [Deployment](deployment.md#limits).

## `synapse health`

Asks a server whether it is [ready](deployment.md#health), and ends with an error when it is not. `--server` names another server than `http://127.0.0.1:7878`.

## `synapse token`

Creates a cluster on a server and prints its admin token and its join token. Save the admin token, because it cannot be shown again.

```bash
synapse token --server http://192.168.1.10:7878 --email you@example.com
```

| Option | Default | Description |
|---|---|---|
| `--server` | see above | Server that gets the cluster |
| `--email` | required | Email of the owner. A server accepts each email once |
| `--token` | none | Keeps this admin token. Use it to give an owner to a cluster that has none, or to create the cluster again on a server that lost its state. `SYNAPSE_TOKEN` is not read |

It asks for a password of 12 to 256 characters, or reads it from `SYNAPSE_PASSWORD`.

## `synapse login`

Signs the owner in with `--email` and the password, and prints a session. It works in place of the admin token for 7 days:

```bash
export SYNAPSE_TOKEN=$(synapse login --email you@example.com)
```

`synapse logout` ends the session in `--token` or `SYNAPSE_TOKEN`.

## `synapse reset-password`

Sets a new password for the owner with `--email`, without the old one. Run it on the machine of the server, while the server runs and as the same user:

```bash
synapse reset-password --email you@example.com
```

| Option | Default | Description |
|---|---|---|
| `--email` | required | Email of the owner |
| `--server` | `http://127.0.0.1:7878` | Address of the server on this machine. `SYNAPSE_SERVER` is not read |
| `--key-file` | `~/.synapse/server-PORT.key` | Key that the server writes each time it starts. Only its user can read it |

It ends every session. In a container, run it with `docker exec -it`.

## `synapse join-token`

Prints the join token of the admin token or of the session in `--token` or `SYNAPSE_TOKEN`.

## `synapse agent`

Starts an agent that pulls and runs tasks.

```bash
synapse agent --server http://192.168.1.10:7878 --token "$JOIN" --name laptop --concurrency 2
```

| Option | Default | Description |
|---|---|---|
| `--server` | see above | Server URL |
| `--token` | required | Join token, used to register. Given an admin token, the agent derives the join token and sends only that |
| `--name` | hostname | Name shown in the node list |
| `--key-file` | `~/.synapse/node.key` | Identity of this node, created on first run |
| `--work-dir` | temporary folder of the system | Folder for the files of the running tasks, on a disk with room for them. Also `SYNAPSE_WORK_DIR`. On Linux, when the temporary folder is in memory (tmpfs), the default is `work` beside the node key |
| `--device` | identifier of the machine | Name of this device. Agents with the same one are one node, and the last to join stays |
| `--label` | none | Extra label for `runs-on`, repeatable |
| `--taint` | none | Refuse the jobs that do not [tolerate](workflows.md#nodes-that-refuse-jobs) this name, repeatable. `on-battery` counts only while the machine is not plugged in |
| `--containers-only` | off | Refuse the commands that name no container image. Also `SYNAPSE_CONTAINERS_ONLY=true` |
| `--concurrency` | CPU count | Number of tasks to run in parallel |
| `--memory-mb` | total memory | Memory offered to tasks. The limits of the tasks running at once never add up to more |
| `--no-remote-install` | off | Refuse the tools the owner asks to [install](#synapse-install-key-tool) on this machine. Also `SYNAPSE_NO_REMOTE_INSTALL` |

Remote installation is allowed on a machine unless you turn it off.

The agent detects OS, architecture, CPU count and total memory automatically. By default it runs one task per core. Lower `--concurrency` on a machine you also use; roughly half your core count is a reasonable start.

The agent runs until you stop it (Ctrl+C, SIGTERM or a closed terminal). It then ends its commands, gives their tasks back to the cluster and deletes its temporary directory, in 8 seconds at most, or 4 on Windows. An agent that was killed cannot do this: the next one that starts deletes the directory it left there or in the temporary folder of the system, or tells in its log which files of a container it could not delete.

## `synapse nodes`

Lists registered agents.

```bash
synapse nodes --server http://127.0.0.1:7878 --token "$ADMIN"
```

Columns: `ID`, `KEY`, `NAME`, `OS`, `ARCH`, `CPU`, `RAM(MB)`, `STATE`, `RUN` (tasks running now), `DONE` (tasks completed), `WRONG` (results that [validation](scheduling-and-reliability.md#validating-results) refused). A second line lists the tools found on a machine.

## `synapse install <key> <tool>`

Installs a tool of the [catalog](protocol-api.md#post-v1nodeskeyinstall) on a machine with `winget` or `apt-get`, waits, and prints the log. Needs the admin token or a session of the owner. With `--detach` it only asks.

```bash
synapse install --token "$ADMIN" 3f9a1c2b go
```

On Windows without administrator rights `python` and `cargo` install for the user through winget. The others come from their official download, checked against a SHA-256 kept in the agent, and go to `%LOCALAPPDATA%\\Synapse\\tools`, which the agent adds to the path of its tasks. On Linux the agent must run as root or have `sudo` that asks for no password.

## `synapse run`

Runs a shell command on one agent and prints its combined output when it finishes.

```bash
synapse run --server http://192.168.1.10:7878 --token "$ADMIN" docker version
```

| Flag | Default | Description |
|---|---|---|
| `--timeout-secs` | `3600` | The process tree is killed after this time |
| `--shell` | `sh` | `cmd` sends the command to the command interpreter of a Windows agent |
| `--image` | none | Container image to run the command in, on a machine with Docker |
| `--retries` | `0` | Attempts after a failed one. At most 10 |
| `--cpu` | `0` | CPUs to [reserve](workflows.md#memory-and-cpu), such as `0.5` or `2`. Set it for a heavy command |
| `--memory-mb` | `0` | Memory to reserve. Set it for a heavy command |
| `--disk-mb` | `0` | Free disk the node must have when the command [starts](scheduling-and-reliability.md#placement) |
| `--runs-on`, `--avoid` | none | Label the node must have, or must not have, repeatable. See [Choosing the nodes](workflows.md#choosing-the-nodes) |
| `--tolerate` | none | Taint of a node to ignore, repeatable |
| `--requires` | none | Tool the machine must have, such as `go`, repeatable |

The command runs through `sh -c` on every system, in a temporary directory that is deleted afterwards. A failed command is not retried without `--retries`. The command prints the output when the task finishes; while it runs, the output is available from [`GET /v1/tasks/{id}/log`](protocol-api.md#get-v1tasksidlog).

## `synapse workflow <file>`

Sends the jobs of a file to the server, which runs them on your agents, and follows them until the last one ends. The file is a [Synapse workflow](workflows.md), a GitHub Actions workflow or a [declarative Jenkinsfile](workflows.md#github-actions-and-jenkins).

| Option | Description |
|---|---|
| `--detach` | Print the id of the workflow and return |
| `--repository` | Repository of a GitHub Actions workflow or a Jenkinsfile, `owner/name` or a Git URL |
| `--ref` | Branch, tag or commit of the repository. Default: its main branch |
| `--input` | Input or parameter of the pipeline, as `NAME=VALUE`, repeatable |
| `--accept` | Run it without what is left out and with the code of other people it downloads |

## `synapse workflows [id]`

Lists the 50 most recent workflows. With an id, shows the jobs of that workflow, their state and why they wait or failed.

## `synapse cancel <id>`

Stops a workflow: the commands that are running are killed and the other jobs never start. With the id of a job, it stops that job alone.

## `synapse free <id>`

Deletes the files that a finished workflow left on the server, or those of one job, and prints how much room that gave back. The logs and the history stay. It refuses work that has not ended, and a job whose files a later job will read.

`synapse run` and `synapse workflow` say so when less than a tenth of the storage of the cluster is left.

## `synapse drain <key>`

Gives no new task to a node and lets it finish the ones it has. Use it before you update, restart or take a machine away. `synapse nodes` shows `draining` while tasks are running and `drained` after the last one.

```bash
synapse drain --token "$ADMIN" 3f9a1c2b
synapse resume --token "$ADMIN" 3f9a1c2b
```

The node stays drained after it or the server restarts, until `synapse resume <key>`. The **Nodes** page has the same buttons.

## `synapse revoke <key>`

Refuses a node from now on. Its agent stops, and its tasks go to other nodes. `<key>` is the start of the value in the `KEY` column of `synapse nodes`.

```bash
synapse revoke --token "$ADMIN" 3f9a1c2b
```

## `synapse key`

Manages the [keys of applications](protocol-api.md#applications): programs that use the cluster within limits, without the token of the owner. From release 0.16.0.

```bash
synapse key create --token "$ADMIN" --max-secs 1800 --max-cpu 4 --daily-cpu-secs 36000 ci
synapse key list --token "$ADMIN"
synapse key limit --token "$ADMIN" --max-secs 3600 ci
synapse key revoke --token "$ADMIN" ci
```

`create` prints the key once. The program uses it as `SYNAPSE_TOKEN`. `limit` replaces every limit, so a limit left out ends. `revoke` also stops the open work of the application.

| Option | Description |
|---|---|
| `--max-secs` | Longest time limit of a task |
| `--max-cpu` | Most CPUs of a task, such as `0.5` or `2` |
| `--max-memory-mb` | Most memory of a task |
| `--max-tasks` | Tasks running at the same time |
| `--daily-cpu-secs` | CPU time of all its tasks in one day, which starts at midnight UTC |
| `--containers-only` | Refuse its commands that name no container image |

## `synapse describe <job id>`

Shows the last events of each task of a job: queued, started on a node, failed, lost with its node, released, cancelled and finished. For a pending task it also says what each node lacks to run it.

```bash
synapse describe --token "$ADMIN" run-1790000000000
```

## `synapse release <task id>`

Queues a [quarantined](scheduling-and-reliability.md#quarantine) task again, with a new set of attempts. `synapse submit` prints the ids of the quarantined tasks of its job.

```bash
synapse release --token "$ADMIN" 7
```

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
| `--out` | required | Directory for downloaded results (created if missing). A name that several tasks return goes to `task-<id>/` |
| `--batch` | `4` | Input files per task |
| `--transfers` | `4` | Tasks sent, and result files received, at the same time |
| `--args` | `image-resize /in /out 256` | Command line given to the module, split on whitespace |
| `--memory-mb` | `512` | Memory limit per task. Refused when no node has that much |
| `--validate` | off | Run each task on more nodes until two [return the same result](scheduling-and-reliability.md#validating-results) |
| `--retries` | `2` | Attempts of each task after the first one. At most 10 |
| `--timeout-secs` | `300` | Wall-clock limit per task |

Behaviour:

1. Uploads the module, unless the server has it, and prints its short hash.
2. Splits the input files into batches and creates one task per batch.
3. Asks for the job and prints progress.
4. Downloads every output of every completed task into `--out`.
5. Prints a per-node summary and the overall throughput.
6. Exits with an error if any task failed. The results of a task released later are not downloaded: read them through the [API](protocol-api.md).

`submit` sends every file in `--input`, skipping hidden files and subdirectories. The first argument in `--args` is the program name the module sees as `argv[0]`.

The module is sent only when the server does not have it. A wait for `submit`, `run` or `workflow` asks less often while nothing changes, up to every 5 seconds, and keeps asking for 5 minutes while the server does not answer.

## `synapse-bench`

A separate binary (`client/bench`) for local measurements. It does not use a server.

```bash
synapse-bench run <task.wasm> [--native PATH] [--images N] [--batch N] [--width PX] [--workers 1,2,4,8]
synapse-bench limits <task.wasm>
synapse-bench runtime
```

- `run` generates images, runs the task over them at several worker counts and prints wall time, throughput and speedup. With `--native`, it also runs a native build of the same task for comparison.
- `limits` runs the task under tight fuel, time and memory limits and prints each outcome. See [Runtime and sandbox](runtime-and-sandbox.md#measured-behaviour).
- `runtime` needs no module. It measures the start of the runtime, the compilation of an empty module and 1,000 empty tasks.

`run` and `runtime` do each case once to warm up, then `--repeat` times (default 5), and print the median, the fastest and the slowest time. Compare two versions on a quiet machine, and trust only a difference larger than that spread. With `--json` each case is one line of JSON.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Success |
| non-zero | An error was printed (connection refused, bad token, failed tasks, invalid arguments) |
