# Concurrency analysis

Commit read: `3cd5854`. Nothing was measured: each statement below is proven by code unless it says *needs benchmark*. Ids point to [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

## Summary

The server runs on a tokio runtime with many threads, but every change and every read of the state passes through one `std::sync::Mutex` (SRV-001). The work done under that lock grows with the retained history (SRV-002, SRV-003, SRV-004). The first step is to make the work under the lock small, and the second is to have one lock per cluster.

## Locks

| Lock | Protects | Taken by | Work while held |
|---|---|---|---|
| `Shared::store` | State of all clusters | Every request, stream look, log chunk, and the reaper | Up to O(C x (T + M + F)) |
| Registry | Owners, keys of nodes, sessions | Each authenticated request | O(1) by key; O(owners) by email (SRV-041) |
| Nonces | Nonces of the last minutes | Each signed request | Sum of the buckets and a SHA-256 (SRV-040) |
| Rates | Counters by address and by cluster | Each request | O(1) |
| Uploads | Reserved bytes | Each upload | O(1) |
| Translation cache | Fetched files | Translations | O(entries), at most 16 MiB held |

No code path was found that holds the store lock across an `await`: the guard is a value of the standard library and is dropped before `journal.saved().await`. Locks are nested in one order only, store, then registry, then its smaller maps, so no deadlock was found. A panic does not stop the server, because a poisoned lock is recovered.

## Work under the store lock

| Operation | Cost now | Finding | Open pull request |
|---|---|---|---|
| Change of a task | O(T + M + W + F) | SRV-002 | #297 |
| Claim | O(T), and O(P x N) for work that cannot be placed | SRV-004, SRV-011 | #297, #312 |
| Reap, each second | O(C x (T + M + F)) | SRV-003 | #297 in part |
| Submission with a project | O(files), with copies | SRV-008 | none |
| Submission with a request key | O(T) | SRV-017 | none |
| Completion | O(T + W x V^2) | SRV-002, SRV-019 | #297 in part |
| Start of a stage | O(outputs + files), with SHA-256 | SRV-018 | none |
| Log chunk | O(C + T + 64 KiB) | SRV-021, SRV-025 | #297 in part |
| Request signed by an application | O(applications of the server) | SRV-007 | none |
| List of nodes | O(N x (T + trust)) | SRV-023 | #297, #306 in part |
| Read of a job | O(T) | SRV-024 | not verified for #306 |

## Work that blocks a runtime thread

- The wait for the store lock itself. A thread that waits serves no other connection (SRV-001).
- Parsing of JSON bodies of up to several megabytes (SRV-027).
- The copy of a batch of files into one answer (SRV-026).
- SHA-256 and the check of the signature for bodies up to 64 KiB (SRV-047). *Needs benchmark*: this may be small.

Already right: hashes of larger bodies, password hashes (two at a time), mail and translations run on the blocking pool with a limit.

## Wake-ups

| Event | Who wakes | Who has work | Finding |
|---|---|---|---|
| New task | All waiting nodes of the cluster | One | SRV-009 |
| Completion | All waiting nodes and all readers | Few | SRV-009 |
| Log chunk | All readers of the cluster | Readers of that task | SRV-025 |
| Nothing, each second | All waiting nodes and all streams | None | SRV-010 |

A waiter registers with `enable()` before it reads the state, so a wake between the read and the wait is not lost.

## Fairness and starvation

- A std mutex does not promise an order. A long reap can be followed by many waiting requests. *Needs benchmark.*
- One cluster with much history slows all the others, because they share the lock (SRV-001) and the order of the writes (SRV-013).
- Inside a cluster a wide job goes before later small jobs (SRV-030).

## Queues and channels

| Channel | Limit |
|---|---|
| Replies of a gRPC stream | 64 |
| Takes of a gRPC stream | 1,024 |
| Watched attempts of a stream | 4,096 |
| Readers of logs per cluster | 64 |
| Changes to the database | No metric of its depth (SRV-014) |

## Target design

```rust
struct Shared {
    clusters: RwLock<HashMap<String, Arc<Mutex<Cluster>>>>,
    totals: Totals,
}

struct Totals {
    bytes: AtomicU64,
    tasks: AtomicUsize,
}
```

1. Make each operation under the lock O(1) or O(log n): SRV-002, SRV-003, SRV-004, SRV-007, SRV-008, SRV-017, SRV-021.
2. Move parsing, hashing and packing out of the lock and off the runtime threads: SRV-018, SRV-026, SRV-027, SRV-040.
3. Give each cluster its own lock (SRV-001). A removed cluster must be marked, so that a request that already holds its `Arc` does not write to it.
4. Give each cluster its own order of writes (SRV-013).

Step 1 comes first: it is smaller, lowers the cost on one core too, and may show that step 3 can wait.

## What to measure

- Wait and hold time of the store lock, by operation.
- Length of each reap.
- Wakes per task given, and claims that return nothing.
- p50, p95 and p99 of a heartbeat while another cluster submits, uploads and prints logs.
- CPU of an idle server by number of connected nodes.
