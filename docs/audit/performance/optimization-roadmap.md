# Optimization roadmap

The order follows dependency and risk. Effort is an estimate for one developer. Details of each id are in [findings.md](findings.md).

## Phase 1: critical fixes

There is no P0 finding. These P1 findings lose disk, memory or work on the machines of users.

| Work | Findings | Effort |
|---|---|---|
| Handle signals in the agent, leave the cluster, clean old folders | CLI-001 | Medium |
| Report and remove files that a container leaves | CLI-002 | Medium |
| Limit the command log and send it from the file | CLI-003 | Medium |
| Restore the retries of the Python SDK | CLI-024, #317 | Written |
| Compact polls in the SDK, with a delay that does not go back | CLI-004 | Small |

**Done when:** each has a test that failed before the change.

## Phase 2: quick wins

| Work | Findings | Effort |
|---|---|---|
| Merge #297, then #312 | SRV-002, SRV-004, SRV-022, SRV-037 | Written |
| Merge #286, #306, #304, #303 and #285 | SRV-006, SRV-024, CLI-021, CLI-026, INF-001, INF-002, INF-003 | Written |
| Metrics for lock, journal, reaper and queue; readiness check | SRV-032, SRV-014, INF-008 | Medium |
| Index the application by digest and the task by request key | SRV-007, SRV-017 | Small |
| Mark a project once instead of walking it for each task | SRV-008 | Small |
| Time limits in the desktop gateway, address outside the session lock | CLI-019, CLI-020 | Small |
| One deadline for a heartbeat, jitter in retries | CLI-013, CLI-014 | Small |
| Missing indexes, SQLite statement cache | SRV-034, SRV-035 | Small |

**Done when:** the metrics give a baseline. Later phases are judged against it.

## Phase 3: resource efficiency

| Work | Findings | Effort |
|---|---|---|
| Wait for events in the agent, fewer helper programs, register before the scan | CLI-006, CLI-007, CLI-008 | Medium |
| One HTTP client pair for each agent | CLI-005 | Small |
| Project cache that survives a restart, copy in the kernel, one disk limit | CLI-016, CLI-017, CLI-018 | Medium |
| `Bytes` in the transfers, upload limit known before the read | CLI-010, CLI-011 | Small to large |
| Profile for small machines, release profile, fewer Wasmtime features | INF-011, INF-005, INF-015 | Small |
| Limit of the SDK results by bytes | CLI-023 | Medium |

## Phase 4: scalability

| Work | Findings | Effort |
|---|---|---|
| Index of leases by expiry, pending tasks by need | SRV-003, SRV-011 | Medium |
| Wake the nodes that can take the work, no poll each second | SRV-009, SRV-010 | Medium |
| Parse, hash and pack outside the lock | SRV-018, SRV-026, SRV-027 | Small |
| One statement for many new tasks, one request for many tasks | SRV-015, SRV-031 | Medium |
| Turns between jobs | SRV-030 | Medium |
| Restart and lost answers without repeated work | SRV-028, SRV-029, SRV-042 | Medium |

## Phase 5: architecture

Start each one only when its condition in [architecture-analysis.md](architecture-analysis.md) is met.

| Work | Findings | Effort |
|---|---|---|
| One lock for each cluster | SRV-001 | Large |
| Files outside the rows, state on demand | SRV-005, SRV-016 | Large |
| One write order for each cluster | SRV-013 | Large |
| Clusters divided between servers | SRV-012 | Very large |

## Phase 6: validation

- Repeatable benchmarks with JSON output (CLI-040), run for each release.
- Load test at 100 and 1,000 simulated nodes, with the results added to [benchmarks.md](benchmarks.md).
- Each machine profile of [resource-efficiency.md](resource-efficiency.md) tested under a memory limit.
- The scores of the [executive summary](executive-summary.md) given again with measurements.

Validation starts with phase 2, not after phase 5. See [validation-plan.md](validation-plan.md).

The P3 and P4 findings that are not named here are best done together with other work in the same file.
