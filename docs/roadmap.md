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
| 12 | Android app with battery, thermal and network controls | Done, tested on an emulator. Physical phones and a permanent signing key pending |
| 13 | Browser worker | Done, at `/join`. Not yet tried on a range of phones |

## Next up

Highest value, in order:

1. **Measure real speed-up** on two or more physical machines, including data transfer, against one machine alone. This decides whether the rest is worth building.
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
- **Optional gRPC** for the native agent. HTTP long-poll stays the baseline so browsers and phones share one protocol.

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
