# Security

Synapse is an early spike built for a **trusted local network**. This page describes what protects you today, what does not, and how the model is meant to harden.

## Current model

| Area | Today |
|---|---|
| Authentication | Admin bearer token for clients. Ed25519-signed requests for agents, enrolled with a join token |
| Revocation | A single node key can be revoked with `synapse revoke` |
| Transport | Plain HTTP, no TLS |
| Task isolation | WebAssembly sandbox (Wasmtime) |
| Resource limits | Memory, fuel and wall-clock enforced per task |
| Filesystem | The task sees only `/in` (read only) and `/out` (read and write) |
| Network from tasks | None |
| Inbound exposure of devices | None. Agents only make outbound connections |
| Module trust | No signing. The server runs any module a client uploads |

## Node identity

Each agent creates an Ed25519 key in `~/.synapse/node.key` and signs every request with it. The agent's token is sent only to register. The server keeps the accepted keys in `~/.synapse/nodes.json`.

Start the server with `--join-token` to give agents a different secret from the one that submits work. Without it, the single token does both, and a removed PC that knows it can still submit commands.

```bash
synapse server --token "$ADMIN" --join-token "$JOIN"
synapse nodes --token "$ADMIN"
synapse revoke --token "$ADMIN" 3f9a1c2b
```

A revoked key is refused. That PC could still enroll a new key while it knows the join token, so change the join token too; agents already enrolled are not affected.

Signatures do not encrypt. Over plain HTTP the tokens can be read on the network, and a captured request can be replayed for five minutes. Machine clocks must agree within that window.

## Shell commands

`synapse run` does **not** use the sandbox. An agent started with `--allow-shell` executes, with its own user's permissions, any command sent by anyone holding the admin token. Traffic is plain HTTP, so the token can be read on the network. Use it only on machines you own, on a network you trust.

## What the sandbox protects

A task cannot:

- Read or write files outside its own input and output directories
- Open network connections
- See environment variables or other processes
- Consume more memory, instructions or time than its limits allow
- Affect other tasks, which have separate stores and directories

The agent also rejects input names that are empty, are `.` or `..`, or contain `/`, `\` or `:` before writing them to disk.

## Known gaps

These are real limitations of the current build.

1. **One admin token.** Anyone holding it can submit work, read results and revoke nodes. There are no per-user identities or roles.
2. **No TLS.** Tokens and all data travel in clear text. Anyone on the network path can read or alter them.
3. **Token comparison is not constant time.**
4. **Unsigned modules.** A client with the admin token can run arbitrary WebAssembly on every agent. Treat that token as the right to run code on all your machines.
5. **Dashboard stores the token in `localStorage`.**
6. **No result verification.** The server trusts what an agent reports, so a compromised agent can return wrong results.
7. **Agents run with the user's privileges.** The sandbox contains the task, but the agent process itself is a normal user process that writes temporary files under the system temp directory.
8. **No rate limiting or request size policy** beyond a 1 GiB body cap.
9. **Memory-only state.** A restart loses the queue and results (accepted node keys are kept), which is not a confidentiality problem but is worth knowing.
10. **Agents are not isolated from each other's task data.** Any enrolled agent can download task inputs and modules and upload outputs for tasks it was not assigned. Enroll only machines you trust.

## Recommendations for now

- Run Synapse only on a private network or behind a VPN you control.
- Do not expose port 7878 to the internet.
- Use a long random token.
- Run agents under a dedicated low-privilege user.
- Do not send sensitive data to machines you do not own.

## Hardening plan

Planned, in rough order:

1. **Short-lived credentials.** A single-use or expiring enrollment token in place of the long-lived join token.
2. **TLS** between agents, clients and the server.
3. **Signed modules.** The operator signs each module with an offline key and agents verify the signature before executing.
4. **Encrypted task payloads** addressed to the destination device.
5. **Scoped task credentials** that expire with the task.
6. **Optional result verification** for untrusted nodes: run a task on more than one node and compare, with an adaptive reputation counter so trusted nodes are checked less often, plus random spot checks.
7. **Per-task caps** on the number of nodes a task may fail on before it is quarantined.

For a deeper discussion of the threat model for untrusted nodes see [Research](research.md).

## Reporting a vulnerability

The project does not have a security contact yet. Until one is published, open a private report with the maintainers rather than a public issue.
