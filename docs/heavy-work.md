# Heavy work from other programs

How a program that works on a project, such as an [MCP](https://github.com/synapseclouddev/synapse-mcp) client or a script, sends heavy commands to the cluster and gets the results back.

All five phases are released, in releases 0.13.0 to 0.17.0. Phase 1 is described in [Files and projects](protocol-api.md#files-and-projects), phase 2 in [Sending a request again](protocol-api.md#sending-a-request-again) and the [log of a task](protocol-api.md#get-v1historyjobtasksidlog), phase 3 in [Workflows](workflows.md#cache), phase 4 in [Applications](protocol-api.md#applications) and phase 5 in [gRPC](protocol-api.md#grpc). Each section names its issue.

## Rules of the design

- The HTTP API stays compatible. New fields are optional, and older clients and agents go on working.
- An agent tells the server which features it has when it registers. A task that needs a feature goes only to nodes that have it, and the refusal says to update the agent.
- What belongs to a task travels in its specification, so it survives a restart of the server without new tables.
- The server never trusts a path, and neither does the agent.

## Phase 1: files in, files out

| Item | Issue |
|---|---|
| Project folder | [#179](https://github.com/synapseclouddev/synapse/issues/179) |
| Generated files and patch | [#180](https://github.com/synapseclouddev/synapse/issues/180) |
| Cancel any job | [#181](https://github.com/synapseclouddev/synapse/issues/181) |

The server keeps each file once per cluster, under its SHA-256, in the same store as the modules. A **project** is a list of paths, digests and executable bits. It is a file of that store too, so its digest names one exact version of a folder.

```mermaid
sequenceDiagram
    participant C as Client
    participant S as Server
    participant A as Agent

    C->>S: POST /v1/files/missing (digests)
    S-->>C: the ones it does not have
    C->>S: PUT /v1/files (only those, many in one body)
    C->>S: PUT /v1/projects (paths and digests)
    S-->>C: digest of the project
    C->>S: POST /v1/tasks (command, project, artifacts, patch)
    A->>S: GET the project, POST /v1/projects/{sha}/files (what it does not have)
    A->>A: rebuild the folder, run the command
    A->>S: PUT outputs: files that match, changes.patch, output.log
```

The client chooses the files. It sends what Git would track, and never a file that looks like a secret.

The files of a project stay while a task or an open workflow needs them. After that they leave with the unused modules: when the room is needed, or at the end of the retention time.

## Phase 2: send once, read little

| Item | Issue |
|---|---|
| Request key | [#182](https://github.com/synapseclouddev/synapse/issues/182) |
| Log from a position, and only its errors | [#183](https://github.com/synapseclouddev/synapse/issues/183) |

The request key is part of the specification of the task, so it lives exactly as long as the task. The same key with other content is an error, not a second task.

## Phase 3: many machines

| Item | Issue |
|---|---|
| Dependency cache of a machine | [#184](https://github.com/synapseclouddev/synapse/issues/184) |
| Files between stages | [#185](https://github.com/synapseclouddev/synapse/issues/185) |

The [cache](workflows.md#cache) is one folder for each cluster and name on one machine. Two tasks may use it at once, as two terminals on one computer share the cache of a package manager.

Splitting tests and merging their reports belongs to the client, because it depends on the test tool. The server only sees a job with several tasks.

## Phase 4: who may do what

| Item | Issue |
|---|---|
| Containers only | [#186](https://github.com/synapseclouddev/synapse/issues/186) |
| Application keys with limits | [#187](https://github.com/synapseclouddev/synapse/issues/187) |
| History of each application | [#188](https://github.com/synapseclouddev/synapse/issues/188) |

The owner gives each application its own key. The server checks the limits when the work is sent and again when a node takes it. Outside a container a command has all the rights of the user of the machine, so the owner can limit a key to containers, and the owner of a machine can refuse such commands, whoever sends them. Both are off by default.

## Phase 5: gRPC

[#189](https://github.com/synapseclouddev/synapse/issues/189). A second way for an agent to speak with the server, over HTTP/2, with the same rules behind it: [gRPC](protocol-api.md#grpc). HTTP stays the base for the dashboard, the browser worker, older agents and proxies that do not pass gRPC. [What a proxy needs](deployment.md#grpc-through-a-proxy).
