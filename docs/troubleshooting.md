# Troubleshooting

Find your symptom. Three commands answer most questions:

```bash
curl http://SERVER:7878/
synapse nodes
synapse describe <job id>
```

The first one must return JSON that names `synapse-server` and its version.

| Symptom | Section |
|---|---|
| The program does not install or start | [Install errors](#install-errors) |
| A machine does not appear or is offline | [Machine offline](#machine-offline) |
| `401 Unauthorized` | [Unauthorized](#unauthorized) |
| A machine was shut out | [Revoked machine](#revoked-machine) |
| A task is refused | [Task refused](#task-refused) |
| A task waits and never starts | [Task pending](#task-pending) |
| A tool is missing | [Missing tool](#missing-tool) |
| Docker jobs do not run | [Docker](#docker) |
| The assistant cannot sign in or connect | [Connector login](#connector-login) |

## Install errors

| Message or behaviour | Fix |
|---|---|
| `GLIBC_2.3x not found` (Linux) | The release files need glibc 2.35 or newer. Upgrade the system or [build from source](development.md) |
| macOS says the program cannot be opened or verified | `xattr -d com.apple.quarantine /usr/local/bin/synapse` |
| Windows shows a warning on `Synapse-Setup.exe` | The files are not signed. Check the SHA-256 against `SHA256SUMS` of the release |
| Installer: "O join token começa com syn_join_..." | Paste the whole join token, not the admin token |
| No `.dmg` for macOS | Desktop installers for macOS stopped after `client/v0.16.0`. Use the command line or [build the app](desktop.md#building) |
| No desktop app in the newest release | Look in the previous `client/vX.Y.Z` release |
| `rustc 1.xx is not supported` | `rustup update`. Synapse needs Rust 1.98 or newer |
| `can't find crate for std` building a task | `rustup target add wasm32-wasip1` |
| Android: `App not installed` when updating | The new APK has another signature. Uninstall the old one first |
| Very long first `cargo` build | Normal: Wasmtime takes several minutes |

## Machine offline

The agent prints `register failed: ... retrying in Ns`, or `synapse nodes` does not list it.

1. Is the agent still running? Closing its window or terminal stops it. A sleeping computer is offline.
2. From that machine run `curl http://SERVER:7878/`. If it fails, the address or network is wrong.
3. Do not use `localhost` or `127.0.0.1` from another machine. The server must listen on `0.0.0.0:7878`, not `127.0.0.1`.
4. Open TCP `7878` in the [firewall](deployment.md#network-requirements) of the server.
5. With the hosted server use `https://`. Plain HTTP is redirected and the redirect drops the token.
6. The list is empty but the agent says `registered`: you look at another cluster. Compare `synapse join-token` with the token of the agent.
7. `another agent of this device joined the cluster`: one device is one node. Stop the other agent or desktop app, or give each its own `--device` and `--key-file`.

The agent reconnects on its own after a server restart. Android: the screen of the app says which rule paused it (charging, Wi-Fi, battery, heat, hours), and battery optimization must be off for the app.

## Unauthorized

| Message | Cause and fix |
|---|---|
| `this server has no cluster with this token` | The cluster was never created here or the server lost its state. `synapse token --email EMAIL --token ADMIN_TOKEN` |
| `the session ended` | 7 days passed or the password changed. Sign in again |
| `this node was revoked` | See [Revoked machine](#revoked-machine) |
| Other `401` | Clients use `syn_admin_...`, agents `syn_join_...`. Also check that the clock of the machine is right within five minutes, that the server is not older than the agent ([upgrade it first](deployment.md#upgrading)), and that a proxy does not change `Host` ([Behind a proxy](deployment.md#behind-a-proxy)) |

## Revoked machine

The owner ran `synapse revoke` or used the dashboard. The agent stops its tasks and ends. To join again as a new node, delete its key file (`~/.synapse/node.key`, or `%USERPROFILE%\.synapse\node.key`), or in the desktop app press **Leave the cluster**, then join again.

A revoked machine that still holds the join token can enroll again with a new key. To shut it out for good, move to a new cluster. To stop work only for a while, use `synapse drain` and `synapse resume`.

## Task refused

The message says what is missing.

| Message | Fix |
|---|---|
| `no online agent that runs commands has the labels [...]` | No connected machine has every `--runs-on` label. Check `synapse nodes` |
| `the label ... is missing` | Add it with `--label`, or change `runs-on` |
| `the task avoids the label ...` | Every machine has a label the job avoids |
| `the task does not tolerate the taint ...` | Add the name to `tolerates` |
| `has the memory this task asks for` | Lower the memory of the job or add a larger machine |
| `shell commands are refused` | Browser nodes, Android without Synapse Linux and old agents run only WebAssembly. `--containers-only` machines need an `image` |
| `the tool ... is missing` | See [Missing tool](#missing-tool) |
| `no two nodes of this cluster can run this task` | `--validate` needs two machines that can take it |
| `server answered 413`, `429` or `507` | A [limit](deployment.md#limits): request size, number of nodes, jobs or tasks, or storage. For a full storage, [`synapse free`](cli-reference.md#synapse-free-id) deletes the files of finished work |

## Task pending

```bash
synapse describe <job id>
```

For a pending task it lists what each machine lacks. Common causes: no machine is online, all are busy (raise `--concurrency` or add machines), memory is reserved by running tasks (each task reserves its memory limit), or the machine is `drained` (`synapse resume <key>`).

**`running`, then `pending` again:** the machine was lost for more than 60 seconds. The task moves to another one, and a command may run twice.

**`quarantined`:** it used all its attempts or lost 3 machines. Fix the cause, then `synapse release <task id>`.

## Missing tool

Agents look for `cargo`, `cmake`, `dotnet`, `gcc`, `git`, `go`, `java`, `make`, `maven`, `node`, `php`, `python` and `ruby`. `synapse nodes` lists what each machine has.

- Install it on the machine, or ask the cluster to: `synapse install <key> go`. This uses winget on Windows and apt on Linux, and needs the owner. On Linux the agent must be root or have `sudo` without a password. Not on macOS.
- A machine started with `--no-remote-install` refuses. Install by hand there.
- A Linux agent that is not root and has no sudo without a password refuses. Run it as root, allow sudo without a password, or install by hand there, then restart the agent.
- Or run the job in a container with `image`, which carries its own tools.
- A program that the agent cannot find but your shell can: the agent started with another `PATH`. Restart it from a shell that finds the program.

## Docker

A machine gets the label `docker` only while `docker version` works for the user of the agent. It is checked every minute, and after a container task fails.

| Behaviour | Fix |
|---|---|
| No `docker` label | Start Docker. In the desktop app, **This machine** offers to start or install it on Windows and Linux |
| Linux: Docker runs but no label | Add the user of the agent to the `docker` group and log in again |
| Windows: Docker Desktop installed, no label | Open it once, accept its terms and wait until it runs |
| `cmd` job with `image` | `shell: cmd` cannot have an `image` |
| Android | No containers |
| Service containers left after a timeout | `docker rm -f` them |

## Connector login

| Message | Fix |
|---|---|
| `SYNAPSE_TOKEN is not set and there is no login` | `uvx synapsecloud-mcp login`, as the user that runs the assistant, then restart it |
| `this is a join token` | Use the admin token, `syn_admin_...`, or a key of an application |
| `holds a placeholder that the client did not replace` | The client does not expand variables in that file. Remove the `env` entry and use the login |
| `handles secrets: run it in a terminal` | Run `login` and `join-token` yourself |
| `cannot reach ...` | Check the address and that the server runs |
| A timeout on the first start | `uvx` is downloading the package. Run `uvx synapsecloud-mcp login` once in a terminal |
| Tools disappear after a week | The session lasts 7 days. Sign in again and restart the client |
| `This application is not known here` | The hosted connector accepts Claude and Claude Code. Leave the client ID empty |
| `Too many attempts` | Wait 15 minutes |
| `This cluster has no owner` | `synapse token --server URL --token ADMIN_TOKEN --email EMAIL` |
| `This Synapse server cannot connect applications` | Update your server to 0.12.0 or newer |

## Live log stays empty

The agent is older than the server, or the program buffers its output (Python needs `PYTHONUNBUFFERED=1`). WebAssembly tasks have no live log.

## WebAssembly task failed

See [outcomes](runtime-and-sandbox.md#outcomes).

- `TimedOut`: raise `--timeout-secs` or use a smaller `--batch`.
- `Trapped` while growing memory: raise `--memory-mb`.
- `Exited(n)`: the module returned an error. Check `--args`, which is split on spaces and starts with the program name.
- `failed to compile module`: build for `wasm32-wasip1`. Component Model and WASI preview 2 modules are not supported.
- `no files in <dir>`: `submit` skips subdirectories and hidden files.
- A validated task goes to quarantine with different results: make the output [deterministic](writing-tasks.md#deterministic-results).

## Browser node does not join

`The server refused this browser` means a join token of another cluster, a wrong clock or a revoked key. A hidden page takes no tasks. Behind a proxy, `/join`, `/worker/` and `/v1/` must all reach the server.

## Still stuck

[Open an issue](https://github.com/synapseclouddev/synapse/issues) with the server log, the agent log, the version (`synapse --version`) and the output of `synapse nodes`. Remove tokens first.
