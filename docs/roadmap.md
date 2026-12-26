# Roadmap

Status of the phased plan. Phase 0 is the validation spike; later phases build the product. Phases 1 to 7 are partly covered by the spike, and are listed with what remains.

## Phases

| Phase | Scope | Status |
|---|---|---|
| 0 | **Spike:** minimal server, agent, Wasmtime with limits, one real task, measurement | Core loop done. Speed-up measurement across real machines pending |
| 1 | Server and agent in Rust | Done |
| 2 | Device registration and heartbeat | Done, with a key pair per node |
| 3 | CPU and RAM detection, declared capacity | Detection done. Capacity-aware placement pending |
| 4 | Isolated WebAssembly execution with limits | Done |
| 5 | Queue, lease, retries, deduplication | Done. Backoff and jitter, graceful `unknown` window pending |
| 6 | Input and output storage | Done, in memory or in PostgreSQL |
| 7 | CLI for submitting tasks | Done |
| 8 | Python SDK with futures, enforced resources, deterministic keys, fail-on-submit | Done in the [SDK](python-sdk.md). Server-side rejection, CPU limits and server-side keys pending |
| 9 | Optional result validation: 2 of 3 replication, adaptive reputation, spot checks | Pending |
| 10 | Device revocation and threat model for third-party nodes | Revocation and isolated clusters done. Threat model pending |
| 11 | Dashboard | Basic read-only dashboard done |
| 12 | Android app with battery, thermal and network controls | Done, tested on an emulator. Physical phones and a permanent signing key pending |
| 13 | Browser worker | Done, at `/join`. Not yet tried on a range of phones |

## Next up

Highest value, in order:

1. **Measure real speed-up** on two or more physical machines, including data transfer, against one machine alone. This decides whether the rest is worth building.
2. **Tests** for lease expiry, deduplication and an end-to-end multi-agent run.
3. **TLS** (see [Security](security.md)).
4. **Configurable task splitting** in `submit`.
5. **Capacity-aware placement:** match each task's memory limit against a node's declared memory, and fail fast at submit time when no node can run it.
6. **Retry backoff and jitter**, and a quarantine for tasks that repeatedly fail.

## Spike success criterion

The total time for a job across two or more nodes, including transferring inputs and outputs, must beat running it on a single machine by a meaningful margin. If the gain does not appear, the rest of the plan loses its reason to exist.

## Planned design changes

- **`Runtime` trait** with backends: Wasmtime (default), Wasmi (devices without JIT) and a native executor (for libraries that cannot compile to WebAssembly, restricted to trusted nodes).
- **Retries and node states:** a short grace period before a lost node's work is reassigned, so a phone that drops Wi-Fi for 30 seconds does not trigger duplicate work.
- **Heartbeat TTL that scales** with cluster size, with jitter, to avoid synchronized heartbeat bursts from thousands of devices.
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
