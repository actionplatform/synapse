# Executive summary

Commit read: `3cd5854` (2026-12-28). All 504 tracked files were identified; 373 were analysed and 131 excluded with a reason ([audit-coverage.md](audit-coverage.md)).

## Conclusion

Synapse is sound for its default limits: 50 nodes and 2,000 tasks for one cluster, on one server. No critical finding was made. The design limits growth beyond one server, and several costs grow with the history that is kept instead of with the work that is open.

The audit read code. It did not run a load test, so it can say how a cost grows but in most cases not how many milliseconds it takes.

| Severity | Findings |
|---|---|
| P0 Critical | 0 |
| P1 High | 12 |
| P2 Medium | 53 |
| P3 Low | 41 |
| P4 Optional | 17 |
| Total | 123 |

## The findings of high severity

| Id | Problem | State |
|---|---|---|
| [SRV-001](findings.md#srv-001) | One mutex protects the state of every cluster | Open |
| [SRV-002](findings.md#srv-002) | Each change adds up the sizes of the whole cluster again | In an open pull request |
| [SRV-003](findings.md#srv-003) | The reaper scans every cluster under the global lock each second | Partly addressed |
| [SRV-004](findings.md#srv-004) | A claim scans every task three times | In an open pull request |
| [SRV-005](findings.md#srv-005) | The whole state, with every byte of the files, is loaded at start and stays in memory | Open |
| [SRV-006](findings.md#srv-006) | PostgreSQL waits for each statement of a transaction | In an open pull request |
| [SRV-007](findings.md#srv-007) | The application of a request is found by a scan of all clusters | Open |
| [SRV-008](findings.md#srv-008) | Each task copies the whole file list of its project | Open |
| [CLI-001](findings.md#cli-001) | The command-line agent leaves its work folder and commands behind on Ctrl-C or SIGTERM | Open |
| [CLI-002](findings.md#cli-002) | Files made by a container can stay on disk, and nobody is told | Open |
| [CLI-003](findings.md#cli-003) | The log of a command has no limit and is read whole into memory, twice | Partly addressed |
| [CLI-004](findings.md#cli-004) | The Python SDK downloads the whole job on each poll, and each finished task makes it poll faster | Partly addressed |

## What to do first

1. Merge the open performance pull requests: #297, then #312, #286, #306, #304 and #285. #317 restores the retries of the Python SDK.
2. Fix the three P1 findings that affect the machines of users: CLI-001, CLI-002 and CLI-003.
3. Add metrics (SRV-032, SRV-014). Without them no later change can be judged.
4. Remove the remaining scans under the state lock: SRV-003, SRV-007, SRV-008, SRV-017.
5. Measure, then decide on one lock for each cluster (SRV-001) and on loading state on demand (SRV-005).

The full order is in [optimization-roadmap.md](optimization-roadmap.md).

## Scores

**Overall: 49 of 100, provisional.** It is the average of the assessed areas by weight. Cost is not assessed and is left out of the average.

| Area | Weight | Score | Standing | Evidence |
|---|---|---|---|---|
| CPU | 8 | 50 | Provisional | Work per change, claim and reap follows the retained history (SRV-002, SRV-003, SRV-004). An idle agent used about 0.27% of one core in a debug build (measured) |
| Memory | 8 | 45 | Provisional | All state and file bytes stay in memory (SRV-005); command logs have no limit (CLI-003). Payload limits exist and are documented |
| I/O | 5 | 50 | Provisional | Left work folders (CLI-001, 1.7 GB measured on one machine), container files (CLI-002), project copied for each task (CLI-016) |
| Network | 6 | 62 | Provisional | Long polls, gRPC and batches are good. Full job answers on each poll (CLI-004), sequential transfers (CLI-012), no jitter (CLI-013) |
| Database | 7 | 50 | Provisional | Group commit and primary keys are good. One round trip or more for each statement (SRV-006), one write order (SRV-013), full load at start (SRV-005) |
| Concurrency | 9 | 35 | Provisional | One mutex for the state of every cluster (SRV-001). No deadlock and no lock held across an `await` was found |
| API | 7 | 55 | Provisional | Answers come from memory. Lookups by scan (SRV-007, SRV-017), no pages for the tasks of a job (SRV-024), no group submission (SRV-031) |
| Dependency | 3 | 72 | Provisional | One TLS stack and trimmed features. Wasmtime keeps every default feature (INF-015) |
| Startup | 3 | 50 | Provisional | Tool scan of about 3.1 s before registration (measured, one run, CLI-008); server start grows with the stored data (SRV-005, not timed) |
| Idle consumption | 6 | 60 | Provisional | Low processor time (measured, debug build), but about 121 timers per second (CLI-006) and helper programs all day (CLI-007). Idle server not measured |
| Architecture | 8 | 62 | Provisional | Clear crates, outbound agents, leases with attempt ids. Memory is the source of truth and one binary holds every role (INF-016) |
| Horizontal scalability | 7 | 15 | Firm | Only one server can be active (SRV-012). Nodes scale out, up to the limits of one server |
| Vertical scalability | 7 | 40 | Provisional | More cores do not raise the rate of state changes (SRV-001); more memory raises what can be stored |
| Infrastructure | 4 | 58 | Provisional | Small image with a user that is not root (44.3 MB measured). CI without a Rust cache (INF-002), no health check (INF-008) |
| Reliability | 6 | 65 | Provisional | Leases, retries, quarantine and durable answers are sound. Signals (CLI-001), restarts (SRV-029) and lost answers (SRV-028) repeat work |
| Observability | 4 | 35 | Firm | No metrics and no log levels (SRV-032, INF-025). Error reports exist |
| Cost | 2 | - | Not assessed | No bill, host size or production load was available |

### Criteria

Each score is a judgement of the reviewers from the findings, inside these bands. It is not a measurement.

| Band | Meaning |
|---|---|
| 85 to 100 | No P1 or P2 finding, and measurements confirm it |
| 70 to 84 | Only bounded problems |
| 50 to 69 | Several P2 findings, or a P1 finding with a narrow effect |
| 30 to 49 | A P1 finding on a main path, or a missing capability |
| 0 to 29 | The capability does not exist by design |

- **Weight:** how much the area matters for a cluster server with agents on the machines of users. The weights add up to 100.
- **Provisional:** the behaviour is proven by code, but the size of the effect was not measured. The score can move when the benchmarks of [benchmarks.md](benchmarks.md) exist.
- **Firm:** the evidence is the presence or absence of a capability, so a benchmark would not change it.
- **Not assessed:** there is no evidence to judge.

No score takes credit for a pull request that is still open.
