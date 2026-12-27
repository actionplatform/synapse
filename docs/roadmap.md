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
| 8 | Python SDK with futures, enforced resources, deterministic keys, fail-on-submit | Done in the [SDK](python-sdk.md). CPU limits of the SDK pending; the server takes a [request key](protocol-api.md#sending-a-request-again) that the SDK does not use yet |
| 9 | Optional result validation: 2 of 3 replication, adaptive reputation, spot checks | Done, per task with [`--validate`](scheduling-and-reliability.md#validating-results) |
| 10 | Device revocation and threat model for third-party nodes | Revocation and isolated clusters done. Threat model pending |
| 11 | Dashboard | Separate app in [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud); the server is an API only |
| 12 | Android app with battery, thermal and network controls | Done, in [synapse-mobile](https://github.com/synapseclouddev/synapse-mobile). Tested on an emulator. Physical phones pending |
| 13 | Browser worker | Done, at `/join`. Not yet tried on a range of phones |

Since the spike, the project also has [workflows](workflows.md) run by the server, a [desktop app](desktop.md), accounts with email and password, limits for shared servers and an [MCP server](https://github.com/synapseclouddev/synapse-mcp).

## Done since release 0.13.0

| Work | Release | Issues |
|---|---|---|
| Project folders in, generated files and patches out | 0.13.0 | [#179](https://github.com/synapseclouddev/synapse/issues/179), [#180](https://github.com/synapseclouddev/synapse/issues/180) |
| Android app in its own repository | 0.13.0 | [#171](https://github.com/synapseclouddev/synapse/issues/171) |
| Request keys, log reads by position or errors, dependency cache, files between stages | 0.14.0 | [#182](https://github.com/synapseclouddev/synapse/issues/182) to [#185](https://github.com/synapseclouddev/synapse/issues/185) |
| Limits of the processors, memory and hours of a node | 0.14.0 | [#174](https://github.com/synapseclouddev/synapse/issues/174) |
| Docker followed without a restart, and installed or started from the desktop app | 0.15.0 | [#206](https://github.com/synapseclouddev/synapse/issues/206) |
| Container-only machines, application keys with limits, history of each application | 0.16.0 | [#186](https://github.com/synapseclouddev/synapse/issues/186) to [#188](https://github.com/synapseclouddev/synapse/issues/188) |
| gRPC between agent and server | 0.17.0 | [#189](https://github.com/synapseclouddev/synapse/issues/189) |
| Tools of each machine, routing by them and remote installation | 0.17.0 | [#214](https://github.com/synapseclouddev/synapse/issues/214) |

## Planned

| Work | Issues |
|---|---|
| Translators out of the dashboard. A Rust version exists in `crates/translate` and is not used yet | [#145](https://github.com/synapseclouddev/synapse/issues/145) |
| Business rules in a core, organised by feature | [#146](https://github.com/synapseclouddev/synapse/issues/146) |
| Folders grouped into server, client and shared | [#142](https://github.com/synapseclouddev/synapse/issues/142) |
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
- **Deterministic keys in every client:** a hash of module, input and resources as the request key, so that identical submissions run once.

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
