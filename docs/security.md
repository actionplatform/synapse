# Security

**Anyone with a cluster admin token, or the password of its owner, can run any command on every machine connected to that cluster with `synapse agent` or the [desktop app](desktop.md), without a sandbox.** The command has the permissions of the user that runs the agent. With `synapse agent --containers-only` a machine refuses the commands that name no container image. Browser nodes run only WebAssembly, and so does the Android app until its companion, Synapse Linux, is installed.

Synapse is an early spike that hosts isolated clusters. This page describes what protects you today, what does not, and how the model is meant to harden.

## Current model

| Area | Today |
|---|---|
| Isolation | Each admin token is a separate cluster. Data never crosses clusters |
| Authentication | Email and password for the owner. Admin bearer token for scripts. Ed25519-signed requests for agents, enrolled with a join token |
| Quotas | Requests per minute, per address and per cluster. Request size, storage, nodes, jobs and tasks, per cluster and in total |
| Revocation | A single node key can be revoked with `synapse revoke` |
| Transport | The server speaks plain HTTP. Agents and the CLI also reach it over HTTPS through a proxy that adds TLS |
| Task isolation | WebAssembly sandbox (Wasmtime). None for shell and Docker commands |
| Resource limits | Memory, fuel and wall-clock enforced per task |
| Filesystem | The task sees only `/in` (read only) and `/out` (read and write) |
| Network from tasks | None |
| Inbound exposure of devices | None. Agents only make outbound connections |
| Result trust | Accepted as reported. Compared between nodes with `--validate` |
| Module trust | No signing. Agents run any module sent by the admin of their cluster |

## Clusters and tokens

One server holds any number of clusters. Anyone who reaches the server can create one, with an email that has no cluster there yet. The email is not verified.

| Value | How it is made | What it allows |
|---|---|---|
| Email and password | Chosen by the owner | Everything in its cluster, through sessions of 7 days |
| Admin token | 32 random bytes, created by the client | Everything in its cluster |
| Key of an application | 32 random bytes, created by the server | [Its own work](#keys-of-applications), within limits |
| Join token | `HMAC-SHA256(admin token)` | Adding machines to the cluster |
| Cluster id | SHA-256 of the join token | Nothing. The server uses it to find the data |

The join token does not reveal the admin token. Clients send the admin token as a bearer token. Agents send the join token only when they register, and an agent that was given the admin token derives the join token itself.

Agents, jobs, tasks, files, modules and revocations are stored per cluster, and task numbers start at 1 in each one. A request can only look inside the cluster of its own token, so guessing an id finds the caller's own data or nothing. An agent also needs the lease of a task to read its inputs, module and project or to send its outputs and result.

The server refuses admin tokens shorter than 32 characters or with little variety. It cannot tell a random token from a predictable long one, so create it with `synapse token`. Whoever has the admin token controls the cluster, and nobody can recover or change it.

## Owners and passwords

- The server keeps an argon2id hash of the password, and only a SHA-256 of each session and recovery token.
- An application can get [a session of its own](protocol-api.md#post-v1sessionsshare) with a code that works once, for 60 seconds, so it never sees the password or the admin token. That session has the same rights as any other, and cannot hand out more.
- A new password ends every session and recovery link of the cluster. It does not change the admin token or the join token.
- Attempts to sign in are limited per email and per public address. Someone who knows the email can use up its attempts and keep the owner from signing in for 15 minutes. Open sessions and the admin token go on working.
- A [recovery link](deployment.md#password-recovery) works once and for 30 minutes. Asking for one gives the same answer for every email. Creating a cluster does tell that an email is taken.
- Whoever reads the mailbox of the owner can take the cluster. So can whoever can read `~/.synapse/server-PORT.key` on the machine of the server, with `synapse reset-password`.
- Clusters created before owners existed keep working with their admin token alone. `synapse token --email EMAIL --token ADMIN_TOKEN`, or **Account** in the dashboard, gives them an owner.

## Node identity

Each agent creates an Ed25519 key in `~/.synapse/node.key` and signs every request with it. The server keeps the accepted keys of each cluster in its [SQLite file or PostgreSQL](deployment.md#where-the-state-is-kept), or in `~/.synapse/nodes.json` when the state is in memory, and forgets a key 30 days after it was last seen or revoked.

```bash
synapse nodes --token "$ADMIN"
synapse revoke --token "$ADMIN" 3f9a1c2b
```

A revoked key is refused in that cluster, and its agent stops the tasks it was running. That PC could still enroll a new key while it knows the join token: leaving the cluster and joining again in the desktop app does it. 

An agent also sends an identifier of its machine, hashed with the cluster id, so that a device that joins again takes the place of its old entry. The server believes it only in a request that carries the join token. Someone with that token who also knows the machine id of another device could push that device out of the list. They get none of its key, reputation or running tasks.

The join token cannot be changed, so to shut the PC out create a new cluster and move the other machines to it.

A signature covers the cluster, the host name, the whole request and a random value that the server remembers while the signature is valid, five minutes on each side of its time. So a captured request cannot be sent again, to another cluster or to another host. Machine clocks must agree within those five minutes. The server compares the host with the `Host` header, or with the names in [`--hosts`](deployment.md#behind-a-proxy) when they are set. Set them when other machines can reach the port of the server directly.

Over [gRPC](protocol-api.md#grpc) the signature of the call covers the same parts, and the agent signs each frame of a stream too.

Two windows remain:

- **Old agents.** Agents up to 0.6.0 sign neither the cluster nor the host, and their requests can be sent again for five minutes. The server refuses that signature from 27 January 2027.
- **Restarts.** The random values are kept in memory. A request captured less than five minutes before the server restarts can be sent once more after it.

Signatures do not encrypt. Over plain HTTP the tokens can be read on the network.

## Keys of applications

Give a program the [key of an application](protocol-api.md#applications) instead of the admin token. The key sends work within the limits that you choose, reads only that work, and cannot manage nodes, accounts or keys. With `--containers-only` its commands run only in a container.

- The project of a task is mounted in the container, and the cache of the application too. The container has the network of the machine.
- A container keeps a careless command away from your files. It is not a wall against a hostile image on a machine that matters.
- A key without `--containers-only` can do on each machine what the user of the agent can do, which includes reading the files of the agent. `synapse agent --containers-only` refuses such commands on one machine, whoever sends them.
- `synapse key revoke` ends the key at once and stops its open work.
- **Update every agent to 0.17.2 or later.** In older versions a command with a container image could make the agent run a program of its project on the machine, outside the container, also with `--containers-only`.

## Dashboard and MCP server

- The [dashboard](https://github.com/synapseclouddev/synapse-cloud) keeps the token or the session in the `localStorage` of the browser, and its own server forwards every call, so whoever runs it sees what passes through.
- The [MCP server](https://github.com/synapseclouddev/synapse-mcp) keeps the login in a file that only your user can read. An assistant that uses it can run any command on the machines of the cluster, so approve its calls as you would your own commands. Text that a task prints comes back to the assistant and can try to steer it.

## Android nodes

The app follows the same rules: the join token only, its own key and revocation. It runs no shell itself. The key, the join token and the settings are in the private storage of the app, outside backups. Without a signing key of the project, an APK proves nothing about who built it, so download it only from the releases of [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile/releases).

Shell commands run in [Synapse Linux](https://github.com/synapseclouddev/synapse-mobile/blob/main/docs/linux.md), a second app that the owner of the phone installs. Android gives it a user of its own, so a command cannot read the node key, the join token or the memory of the first app. Only an app with the same signing key can send it commands. A command still uses the network of the phone, so let only people you trust send work.

## Browser nodes

The page at `/join` makes a browser a node with the rules above: the join token only, its own key and revocation. A few points are different:

- The private key is in the `localStorage` of the browser and the join token in its `sessionStorage`. Any page served from the same address could read them.
- The page can run only what the server sends. Whoever controls the server, or the network path without TLS, controls that code, inside the sandbox of the browser.
- Tasks run in a Web Worker with a content policy that blocks the network, and they get only the WASI functions. The page cannot be framed by other sites, and it takes no task until its owner presses the button.
- Requests are signed in JavaScript with [noble-ed25519 and noble-hashes](https://github.com/paulmillr/noble-ed25519), because browsers do not offer their own signatures to pages without HTTPS.

## Shell commands

`synapse run` and workflows do **not** use the sandbox. Every `synapse agent` executes, with its own user's permissions, any command sent by anyone holding the admin token. The server receives that token, so whoever controls the server can do the same. Over plain HTTP the token can be read on the network. Connect only machines you own, to a server you trust.

The `--allow-shell` argument of older versions is accepted and ignored, so installed services still start. A machine that did not use it runs commands once its agent is upgraded.

## Remote installation of tools

The owner of a cluster can ask a machine to install a tool, from the dashboard, the command line or the connector. **This is allowed by default.** To refuse it on a machine:

| How the machine joined | Turn it off with |
|---|---|
| `synapse agent` | `--no-remote-install`, or `SYNAPSE_NO_REMOTE_INSTALL=1` |
| Desktop app | The setting on the join screen or on **This machine** |

- Only the owner asks: the admin token, a session of the owner, or an application the owner signed in. A key of an application is refused.
- Only a name of a fixed catalog is sent, never a command. The agent builds the `winget` or `apt-get` call itself, so a server cannot run anything else through this.
- The agent refuses the order when the setting is off, whatever the server says.
- It runs with the rights of the agent and never asks for more. On Windows without administrator rights it downloads the official build of the tool, refuses it unless its SHA-256 is the one kept in the agent, and unpacks it in the folder of the user. On Linux it fails when it is not root and `sudo` needs a password.
- The server records who asked, when, the result and the end of the log.

A package manager installs what its repository holds, so trust it as much as the machine already does. Machines that were already in a cluster accept installations once their agent is updated.

## Actions of other people

The **Workflows** page of the dashboard and `synapse workflow` can run [GitHub Actions workflows and Jenkinsfiles](workflows.md#github-actions-and-jenkins). They bring code that you did not write, and it runs as a shell command: with the permissions of the agent, without a sandbox. Both list it before it runs, and ask you to agree.

| What | From | Check |
|---|---|---|
| The code of the repository and its submodules | The repository written beside **Run workflow**, or in `--repository` | The branch, tag or commit you give |
| Actions named in `uses` | `github.com/<owner>/<name>` | The ref in the file. A tag or a branch can move, a full commit SHA cannot |
| uv, for `setup-python` | Releases of `astral-sh/uv` | A fixed version and SHA-256 |
| Python, for `setup-python` | Builds of `astral-sh/python-build-standalone`, or PyPy, downloaded by uv | The SHA-256 that uv carries |
| Node.js, for `setup-node` and JavaScript actions | `nodejs.org` | The SHA-256 published beside it, over HTTPS |
| Container images | The registry in the image name | The tag or digest in the file |

- An action can read every file the user of the agent can read, and reach the network of that machine. Write actions as `owner/name@<full commit SHA>`, run only pipelines you trust, and run the agent under a dedicated user or in a virtual machine.
- Synapse gives no token or secret to a pipeline. The clone uses the Git credentials of the node, but the steps get an empty home directory. That avoids accidents. It does not stop code that looks for the real one.
- Python, Node.js and uv stay in `~/.synapse/tools`, and the jobs that follow use them without a new check. A hostile job can change them. Delete the directory after running something you do not trust.
- The server, or `synapse workflow` on your machine, reads `action.yml` files and reusable workflows from `raw.githubusercontent.com`, so GitHub sees its address and the names of these files. No token is sent there. The server reads only from that address, follows no redirect and keeps a file for one minute. It does not store the text of the pipeline.

## What the sandbox protects

A task cannot:

- Read or write files outside its own input and output directories
- Open network connections
- See environment variables or other processes
- Consume more memory, instructions or time than its limits allow
- Affect other tasks, which have separate stores and directories

The agent also rejects input names that are empty, are `.` or `..`, or contain `/`, `\` or `:` before writing them to disk.

It sends back only regular files of the output directory, of up to 1 GiB each. A link there fails the task, because it could point outside the sandbox. Task directories are created for each agent process and only its user can open them.

## Wrong results

A task sent with `--validate` is [compared between nodes](scheduling-and-reliability.md#validating-results), which exposes a broken or tampered machine that acts alone. It does not protect against:

- **Nodes that lie together.** Two equal wrong results win, and the honest third node is the one marked as wrong. One person can enroll several keys with the join token.
- **A trusted node that lies rarely.** A node with 100 confirmed results is checked about once in 100 tasks. The wrong results it returned before it was caught stay accepted.
- **Tasks sent without it**, and shell or container commands, which cannot be validated.
- **Reading the data.** Every node that runs a task sees its inputs.

## Known gaps

These are real limitations of the current build.

1. **One admin token per cluster.** Anyone holding it can submit work, read results and revoke nodes. A cluster has one owner and no other users. Give programs the [key of an application](#keys-of-applications).
2. **No TLS in the server itself.** At an `http://` address, tokens and all data travel in clear text, and anyone on the network path can read or alter them. Put a proxy that adds TLS in front and use its `https://` address.
3. **The operator of the server can read everything.** Tokens, inputs and results reach the server in clear text.
4. **Unsigned modules.** A client with the admin token can run arbitrary WebAssembly on every agent. It can also run any shell command on every `synapse agent`, without a sandbox. Treat that token as full access to all the machines of the cluster.
5. **The browser worker stores its key in `localStorage`** of the server's address.
6. **Results are trusted by default.** Without `--validate` the server accepts what an agent reports, so a compromised agent can return wrong results. See [Wrong results](#wrong-results) for what validation leaves open.
7. **A command is ended by finding its processes.** On Linux and macOS the agent looks for the group of the command, a variable that its processes inherit, and their children. A process that leaves its parents and clears its environment before the agent looks can go on. Use a container for commands that you do not trust.
8. **Agents run with the user's privileges.** The sandbox contains the task, but the agent process itself is a normal user process that writes temporary files under the system temp directory.
9. **Few limits per person.** One public address can send 12000 requests per minute, hold at most half of the uploads in progress, add at most 500 new node keys and create at most 100 clusters per day. People who share an address share these limits. The other quotas stop one cluster from using the whole server, but anyone can create many clusters with invented emails, and with enough of them fill the total limits.
10. **State is not encrypted at rest.** In the [SQLite file or in PostgreSQL](deployment.md#where-the-state-is-kept), commands, environment variables, inputs and results are stored as sent until the job is deleted. The admin token and the password are never stored. The join token of a cluster with an owner is, because the owner sees it after signing in. Whoever can read the database can read the data of every cluster. On macOS and Linux only the user of the server can read the SQLite file. With `--state memory` nothing but the node keys, owners and sessions is written.
11. **Containers and shell commands of one agent share a machine.** Isolation between clusters is on the server. A machine that joins two clusters runs the work of both.

## Recommendations for now

- Run your own server, on a private network or behind a VPN or a TLS proxy, for anything that matters.
- On a public server, send nothing sensitive and do not connect agents on machines you care about: whoever captures the admin token, or controls the server, can run any command on them.
- Create clusters with `synapse token` and keep the admin token and the password in a password manager.
- Run agents under a dedicated low-privilege user.
- Do not send sensitive data to machines you do not own.

## Hardening plan

Planned, in rough order:

1. **Short-lived credentials.** A single-use or expiring enrollment token in place of the fixed join token.
2. **TLS in the server itself**, without a proxy.
3. **Signed modules.** The operator signs each module with an offline key and agents verify the signature before executing.
4. **Encrypted task payloads** addressed to the destination device.
5. **More limits per address**, for storage and nodes.

For a deeper discussion of the threat model for untrusted nodes see [Research](research.md).

## Reporting a vulnerability

Report it in private through [GitHub](https://github.com/synapseclouddev/synapse/security/advisories/new), not in a public issue. The [security policy](https://github.com/synapseclouddev/synapse/blob/master/SECURITY.md) says what to include and what to do if the form is not available.
