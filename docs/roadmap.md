# Roadmap

Status of the phased plan. Phase 0 is the validation spike; later phases build the product. Phases 1 to 7 are partly covered by the spike, and are listed with what remains.

## Phases

| Phase | Scope | Status |
|---|---|---|
| 0 | **Spike:** minimal server, agent, Wasmtime with limits, one real task, measurement | Core loop done. Speed-up measurement across real machines pending |
| 1 | Server and agent in Rust | Done |
| 2 | Device registration and heartbeat | Done, with a key pair per node |
| 3 | CPU and RAM detection, declared capacity | Done. Tasks are [placed](scheduling-and-reliability.md#placement) by declared memory and refused at submission when no node can run them |
| 4 | Isolated WebAssembly execution with limits | Done |
| 5 | Queue, lease, retries, deduplication | Done, with a [wait between attempts](scheduling-and-reliability.md#wait-between-attempts), a grace window for silent nodes and [quarantine](scheduling-and-reliability.md#quarantine) |
| 6 | Input and output storage | Done, in SQLite, PostgreSQL or memory |
| 7 | CLI for submitting tasks | Done |
| 8 | Python SDK with futures, enforced resources, deterministic keys, fail-on-submit | Done in the [SDK](python-sdk.md). CPU limits and server-side keys pending |
| 9 | Optional result validation: 2 of 3 replication, adaptive reputation, spot checks | Done, per task with [`--validate`](scheduling-and-reliability.md#validating-results) |
| 10 | Device revocation and threat model for third-party nodes | Revocation and isolated clusters done. Threat model pending |
| 11 | Dashboard | Separate app in [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud); the server is an API only |
| 12 | Android app with battery, thermal and network controls | Done, in [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile). Tested on an emulator. Physical phones pending |
| 13 | Browser worker | Done, at `/join`. Not yet tried on a range of phones |

Since the spike, the project also has [workflows](workflows.md) run by the server, a [desktop app](desktop.md), accounts with email and password, limits for shared servers and an [MCP server](https://github.com/synapseclouddev/synapse-mcp).

## In progress

Open pull requests. None of this can be used yet.

| Work | Where |
|---|---|
| Release 0.12.0: a revoked machine stops, lost tasks move at once, one node per device, waiting reads of logs and usage of phones | [synapse#196](https://github.com/synapseclouddev/synapse/pull/196) |
| Cancel any job, with `synapse cancel` | [synapse#194](https://github.com/synapseclouddev/synapse/pull/194) |
| Sign in to a hosted MCP server from the dashboard | [synapse-cloud#29](https://github.com/synapseclouddev/synapse-cloud/pull/29) |
| Download of the Android app from its own repository on the website | [synapse-cloud#20](https://github.com/synapseclouddev/synapse-cloud/pull/20) |
| Release 0.3.0 of the MCP server | [synapse-mcp#8](https://github.com/synapseclouddev/synapse-mcp/pull/8) |
| Android screen in three tabs | [synapse-mobile#7](https://github.com/synapseclouddev/synapse-mobile/pull/7) |
| A Python pipeline in Debian on Android, as a test | [synapse-mobile#4](https://github.com/synapseclouddev/synapse-mobile/pull/4) |

## Planned

| Work | Issues |
|---|---|
| Project folders in, generated files and patches out | [#179](https://github.com/synapseclouddev/synapse/issues/179), [#180](https://github.com/synapseclouddev/synapse/issues/180) |
| Repeated submits, partial log reads, dependency cache, files between stages | [#182](https://github.com/synapseclouddev/synapse/issues/182) to [#185](https://github.com/synapseclouddev/synapse/issues/185) |
| Container-only machines, application keys with limits, record of what each application ran | [#186](https://github.com/synapseclouddev/synapse/issues/186) to [#188](https://github.com/synapseclouddev/synapse/issues/188) |
| gRPC | [#189](https://github.com/synapseclouddev/synapse/issues/189) |
| Limit the CPU, memory and hours a device gives | [#174](https://github.com/synapseclouddev/synapse/issues/174) |
| Reorganisation: translators out of the dashboard, business rules in a core, folders by role, Android app out of this repository | [#145](https://github.com/synapseclouddev/synapse/issues/145), [#146](https://github.com/synapseclouddev/synapse/issues/146), [#142](https://github.com/synapseclouddev/synapse/issues/142), [#171](https://github.com/synapseclouddev/synapse/issues/171) |
| iOS app | [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile) |

## Next up

Highest value, in order:

1. **Measure real speed-up** ([#31](https://github.com/synapseclouddev/synapse/issues/31)) on two or more physical machines, including data transfer, against one machine alone. This decides whether the rest is worth building.
2. **Tests** with several real agents running one job end to end.
3. **TLS in the server itself**; agents and the CLI already reach it over HTTPS through a proxy (see [Security](security.md)).
4. **Configurable task splitting** in `submit`.

## Spike success criterion

The total time for a job across two or more nodes, including transferring inputs and outputs, must beat running it on a single machine by a meaningful margin. If the gain does not appear, the rest of the plan loses its reason to exist.

## Planned design changes

- **`Runtime` trait** with backends: Wasmtime (default), Wasmi (devices without JIT) and a native executor (for libraries that cannot compile to WebAssembly, restricted to trusted nodes).
- **Heartbeat TTL that scales** with cluster size, with jitter, to avoid synchronized heartbeat bursts from thousands of devices.
- **[Heavy work](heavy-work.md):** project folders, generated files, dependency caches, application keys with limits and gRPC.
- **Idempotency keys:** deterministic task keys (hash of module, input and resources) to deduplicate identical submissions.
- **Optional gRPC** ([#189](https://github.com/synapseclouddev/synapse/issues/189)) for the native agent. HTTP long-poll stays the baseline so browsers and phones share one protocol.

## Agent modalities

| Modality | Purpose | Notes |
|---|---|---|
| Native Agent | Sustained performance on computers and servers | Working |
| Mobile Agent (Android) | Use phones with battery, temperature and network rules | Working on an emulator, see [Android agent](android.md). Wasmtime is Tier 3 on Android. Wasmi is the fallback. iOS later, interpreter only |
| Browser Agent | Join from a web page with no install | Working, see [Browser worker](browser-worker.md). Small tasks, only while the page is active, memory budget of roughly 256 to 512 MB on mobile |

## Out of scope

- Tightly coupled workloads and shared memory between tasks
- Distributed training of large models
- Running tasks that need network access from inside the sandbox
- A public marketplace of untrusted compute
