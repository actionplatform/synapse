# Architecture analysis

Commit read: `3cd5854`. Statements are proven by code unless marked. The general description of the system is in [docs/architecture.md](../../architecture.md).

## Current architecture

```text
CLI, Python SDK, dashboard, desktop          agents (native, Android, browser)
            | HTTP                                 | gRPC or HTTP, outbound only
            v                                      v
  +------------------------- one server process -------------------------+
  | axum and tonic -> identity, rates, signatures                        |
  |        -> one mutex -> state of all clusters in memory, files too    |
  |                            | changes, in one order                   |
  |                            v                                         |
  |                 journal channel -> one writer                        |
  +----------------------------|-----------------------------------------+
                               v
                    SQLite or PostgreSQL (read only at start)
```

| Part | Role | Notes |
|---|---|---|
| `shared/core` | Business rules, no network | State, scheduling, workflows, translation |
| `server` | HTTP, gRPC, persistence | One active process |
| `client/agent`, `client/runtime` | Pull work, run it in a sandbox, a shell or a container | One slot for each core by default |
| `client/cli` | One binary with server, agent and commands | INF-016 |
| `client/desktop` | Window, loopback gateway, server or agent in process | Dashboard from another repository |
| `shared/link`, `shared/protocol` | gRPC and HTTP clients with one signature scheme | Falls back to HTTP |

## What works well

- Agents only dial out and pull work, so a slow node slows nobody else.
- Leases with attempt ids refuse late results, and lost work returns to the queue.
- An answer means that the change is durable, and many requests share one commit.
- Reads never wait for the database.
- Limits exist for each cluster, for each address and for the server.
- The rules live in one crate without I/O, so the state can be changed and tested apart from the network.

## Bottlenecks

| Order | Bottleneck | Grows with | Findings |
|---|---|---|---|
| 1 | Work done under the one state lock | Retained tasks, clusters, applications | SRV-002, SRV-003, SRV-004, SRV-007, SRV-008, SRV-017 |
| 2 | The lock itself | Active clusters | SRV-001 |
| 3 | One order of writes, one round trip for each statement | Changes and bytes of all clusters | SRV-006, SRV-013, SRV-015 |
| 4 | State and files in memory, loaded in full at start | Stored bytes | SRV-005, SRV-016 |
| 5 | One active server | Everything above | SRV-012 |
| 6 | Wake-ups and polls | Connected slots and streams | SRV-009, SRV-010 |

The order is by dependency, not by measured cost. Which of them limits a real server first is unknown until the metrics of SRV-032 exist.

## Recommended architecture

Only changes that a finding supports are listed. Each step has a condition. If the condition is not met, the step is not worth its risk.

| Step | Change | Evidence today | Condition to start |
|---|---|---|---|
| 1 | Keep indexes and totals next to the state, so that work under the lock is O(1) or O(log n) | Proven by code; #297 and #312 do a part | None. It helps on one core too |
| 2 | Parse, hash and pack outside the lock | Proven by code (SRV-018, SRV-026, SRV-027) | None |
| 3 | Metrics for lock, journal, reaper and queue | Proven by code (SRV-032, SRV-014) | None |
| 4 | One lock for each cluster, server totals in atomics | The serialisation is proven, the wait is not measured | The lock wait stays visible after steps 1 and 2 |
| 5 | Files outside the rows, read on demand through a bounded cache | Proven by code (SRV-005, SRV-016) | Start time or memory passes the goal of the operator |
| 6 | One write order for each cluster | Proven by code (SRV-013) | The commit wait of small requests follows the uploads of others |
| 7 | Several servers, each the owner of some clusters | Proven limit (SRV-012) | One server at its limit after steps 1 to 6, or a need for restarts without an outage |

### Not recommended

- **Microservices, a message broker or a distributed cache.** No finding shows a need. They would add round trips to paths that now answer from memory.
- **Several servers now.** Without step 5 each takeover loads the full state, and without steps 1 to 4 one server is not yet used well.
- **A new language or a new framework.** No finding comes from either.
