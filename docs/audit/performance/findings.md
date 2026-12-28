# Findings

Commit read: `3cd5854` (2026-12-28). Line numbers are those of that commit. Pull request states were read on 2026-12-28.

Three parts of the audit wrote 130 findings: 50 for the server and the shared core (SRV), 50 for the client side (CLI) and 30 for infrastructure, dependencies, desktop and observability (INF). Seven described the same problem twice and were merged, so 123 remain.

## How to read

- **Severity:** P0 critical, P1 high, P2 medium, P3 low, P4 optional. A merged finding keeps the higher of the two.
- **Proven by code:** the behaviour follows from the lines given. This says nothing about the size of the effect.
- **Measured:** a number that was read from a machine, a registry or a CI run.
- **Calculated:** arithmetic on constants in the source.
- **Needs benchmark:** the effect has no number yet.
- **Effort:** an estimate for one developer.
- Code extracts are shortened.
- Letters: C clusters, T retained tasks, P pending tasks, N nodes, J jobs, W open workflows, V stages of a workflow, M modules, F files, A applications.

## Count

| Severity | Findings |
|---|---|
| P0 Critical | 0 |
| P1 High | 12 |
| P2 Medium | 53 |
| P3 Low | 41 |
| P4 Optional | 17 |
| Total | 123 |

| State | Findings |
|---|---|
| Fixed after the snapshot | 1 |
| In an open pull request | 8 |
| Partly addressed | 22 |
| Open | 92 |

A finding in an open pull request is not fixed until that pull request is merged and its validation is done.

## Merged ids

| Id | Now part of |
|---|---|
| CLI-039 | [INF-005](#inf-005) |
| INF-009 | [CLI-001](#cli-001) |
| INF-010 | [SRV-042](#srv-042) |
| INF-020 | [CLI-019](#cli-019) |
| INF-021 | [CLI-038](#cli-038) |
| INF-023 | [CLI-037](#cli-037) |
| INF-024 | [SRV-032](#srv-032) |

## Index

| Id | Severity | Category | Finding | State |
|---|---|---|---|---|
| [SRV-001](#srv-001) | P1 | Concurrency | One mutex protects the state of every cluster | Open |
| [SRV-002](#srv-002) | P1 | Algorithm | Each change adds up the sizes of the whole cluster again | In an open pull request |
| [SRV-003](#srv-003) | P1 | Workers | The reaper scans every cluster under the global lock each second | Partly addressed |
| [SRV-004](#srv-004) | P1 | Queue | A claim scans every task three times | In an open pull request |
| [SRV-005](#srv-005) | P1 | Database | The whole state, with every byte of the files, is loaded at start and stays in memory | Open |
| [SRV-006](#srv-006) | P1 | Database | PostgreSQL waits for each statement of a transaction | In an open pull request |
| [SRV-007](#srv-007) | P1 | API | The application of a request is found by a scan of all clusters | Open |
| [SRV-008](#srv-008) | P1 | Algorithm | Each task copies the whole file list of its project | Open |
| [SRV-009](#srv-009) | P2 | Queue | One event wakes every waiting node of the cluster | Partly addressed |
| [SRV-010](#srv-010) | P2 | Workers | Waiting nodes and streams poll each second | Partly addressed |
| [SRV-011](#srv-011) | P2 | Queue | Tasks that no free node can take are examined by each claim | Partly addressed |
| [SRV-012](#srv-012) | P2 | Architecture | Only one server can be active | Open |
| [SRV-013](#srv-013) | P2 | Database | All writes pass through one ordered lane | Partly addressed |
| [SRV-014](#srv-014) | P2 | Observability | The depth and the age of the write journal are not visible | Open |
| [SRV-015](#srv-015) | P2 | Database | A new task writes three rows, and one of them is always the same | Partly addressed |
| [SRV-016](#srv-016) | P2 | Database | Files are stored in the rows of the main database | Open |
| [SRV-017](#srv-017) | P2 | Idempotency | The request key is searched in every task | Open |
| [SRV-018](#srv-018) | P2 | Workflows | A workflow stage without room repeats its hand-over each second | Open |
| [SRV-019](#srv-019) | P2 | Workflows | Each completion steps every open workflow | Open |
| [SRV-020](#srv-020) | P2 | Memory | Each shard holds its own copy of the variables of its stage | Open |
| [SRV-021](#srv-021) | P2 | Algorithm | The room of the server is summed over all clusters on each write | Open |
| [SRV-022](#srv-022) | P2 | API | The access check of a module or a project scans all tasks | In an open pull request |
| [SRV-023](#srv-023) | P2 | API | The list of nodes scans the tasks and the trust table for each node | Partly addressed |
| [SRV-024](#srv-024) | P2 | API | Reading a job scans all tasks and returns all of its tasks | Partly addressed |
| [SRV-025](#srv-025) | P2 | Streaming | A log chunk moves the buffer and wakes every reader of the cluster | Partly addressed |
| [SRV-026](#srv-026) | P2 | API | A download of project files is packed whole before the first byte | Open |
| [SRV-027](#srv-027) | P2 | Concurrency | Large JSON is parsed on the runtime threads and partly under the lock | Open |
| [SRV-028](#srv-028) | P2 | Workers | A lease given to a caller that left waits for its expiry | Open |
| [SRV-029](#srv-029) | P2 | Workers | A restart counts a loss for every running task | Open |
| [SRV-030](#srv-030) | P2 | Queue | The queue has one order, without shares or priorities | Open |
| [SRV-031](#srv-031) | P2 | API | Tasks are submitted one request at a time | Open |
| [SRV-032](#srv-032) | P2 | Observability | The server has no metrics for its own bottlenecks | Open |
| [SRV-033](#srv-033) | P3 | Database | One refused change makes the whole batch run again, one by one | Partly addressed |
| [SRV-034](#srv-034) | P3 | Database | Some conditions of the writes have no index | Open |
| [SRV-035](#srv-035) | P3 | Database | SQLite builds each statement text again and keeps few prepared | Open |
| [SRV-036](#srv-036) | P3 | Database | Each step of a task writes its whole history again | Open |
| [SRV-037](#srv-037) | P3 | API | Each application description counts the running tasks again | In an open pull request |
| [SRV-038](#srv-038) | P3 | API | Filters of the history are applied by a scan | Open |
| [SRV-039](#srv-039) | P3 | Memory | Uploads grow their buffer step by step | Open |
| [SRV-040](#srv-040) | P3 | Concurrency | The nonce store hashes and sums inside its lock | Open |
| [SRV-041](#srv-041) | P3 | Accounts | Owners are found by a scan, and the file mode writes all of them | Open |
| [SRV-042](#srv-042) | P3 | Operations | A stop does not let the running requests end | Open |
| [SRV-043](#srv-043) | P3 | Correctness | The counters of an empty cluster are forgotten | Open |
| [SRV-044](#srv-044) | P3 | Idempotency | A repeated completion is answered with a conflict | Open |
| [SRV-045](#srv-045) | P3 | Correctness | A refused write leaves the memory ahead of the database | Open |
| [SRV-046](#srv-046) | P3 | API | Files of the worker page are sent whole on each visit | Partly addressed |
| [SRV-047](#srv-047) | P3 | CPU | Bodies are hashed twice on the runtime threads | Open |
| [SRV-048](#srv-048) | P4 | Micro-optimisation | Small repeated costs on the server | Open |
| [SRV-049](#srv-049) | P4 | Browser worker | The browser worker downloads and hashes in sequence | Open |
| [SRV-050](#srv-050) | P4 | Translation | Lookups of the pipeline translator | Open |
| [CLI-001](#cli-001) | P1 | Disk I/O | The command-line agent leaves its work folder and commands behind on Ctrl-C or SIGTERM | Open |
| [CLI-002](#cli-002) | P1 | Disk I/O | Files made by a container can stay on disk, and nobody is told | Open |
| [CLI-003](#cli-003) | P1 | Memory | The log of a command has no limit and is read whole into memory, twice | Partly addressed |
| [CLI-004](#cli-004) | P1 | Network | The Python SDK downloads the whole job on each poll, and each finished task makes it poll faster | Partly addressed |
| [CLI-005](#cli-005) | P2 | Network | Each command task builds two more HTTP clients | Open |
| [CLI-006](#cli-006) | P2 | CPU | An idle agent wakes about 121 times per second | Open |
| [CLI-007](#cli-007) | P2 | CPU | The agent starts helper programs all day, also when idle | Open |
| [CLI-008](#cli-008) | P2 | CPU | Registration waits for Docker and for a tool scan in sequence | Open |
| [CLI-009](#cli-009) | P2 | CPU | The processor limit on Unix reads every process each 200 ms for each command | Open |
| [CLI-010](#cli-010) | P2 | Memory | Transfers hold and copy whole files | Partly addressed |
| [CLI-011](#cli-011) | P2 | Network | The agent does not know the upload limit of the server | Open |
| [CLI-012](#cli-012) | P2 | Network | Files go one at a time, each with its own round trips | Partly addressed |
| [CLI-013](#cli-013) | P2 | Network | Retries have no jitter, and every slot retries alone | Open |
| [CLI-014](#cli-014) | P2 | Network | A heartbeat in trouble can last longer than the lease | Open |
| [CLI-015](#cli-015) | P2 | Network | Transfers and heartbeats share one gRPC connection | Open |
| [CLI-016](#cli-016) | P2 | Disk I/O | Every task reads, hashes and writes the whole project again | Open |
| [CLI-017](#cli-017) | P2 | Cache | The project cache is deleted at each restart | Open |
| [CLI-018](#cli-018) | P2 | Cache | Dependency caches have a limit per cluster, but no check of free disk | Partly addressed |
| [CLI-019](#cli-019) | P2 | CPU | The desktop gateway takes the session lock on async threads while slow work holds it | Open |
| [CLI-020](#cli-020) | P2 | Network | The desktop gateway has no time limits for the server | Open |
| [CLI-021](#cli-021) | P2 | Network | The CLI polls at a fixed 500 ms and stops at the first error | Partly addressed |
| [CLI-022](#cli-022) | P2 | Cache | The SDK sends the module again for every submit | Partly addressed |
| [CLI-023](#cli-023) | P2 | Memory | The SDK keeps the outputs of up to 1,024 results, and all inputs while a map runs | Open |
| [CLI-024](#cli-024) | P2 | Network | The SDK opens a connection for each request, and task creation cannot be repeated safely | Partly addressed |
| [CLI-025](#cli-025) | P2 | CPU | Slots compile the same module at the same time | Fixed after the snapshot |
| [CLI-026](#cli-026) | P2 | Memory | Slots take tasks without a look at free memory | Partly addressed |
| [CLI-027](#cli-027) | P3 | Network | Usage reports go out each 5 s even when nothing changes | Open |
| [CLI-028](#cli-028) | P3 | Network | The gRPC channel sends a ping each 10 s when idle | Open |
| [CLI-029](#cli-029) | P3 | Network | Live logs of all commands wait for each other, and the full log is sent again at the end | Open |
| [CLI-030](#cli-030) | P3 | Disk I/O | The output of a container is written to disk twice | Open |
| [CLI-031](#cli-031) | P3 | Cache | The module cache counts modules, not bytes, and nothing is kept on disk | Partly addressed |
| [CLI-032](#cli-032) | P3 | CPU | WebAssembly runs with both fuel and epoch checks | Open |
| [CLI-033](#cli-033) | P3 | Cache | Tasks that start together download the same project files | Open |
| [CLI-034](#cli-034) | P3 | Disk I/O | A slot deletes the task folder before it asks for more work | Open |
| [CLI-035](#cli-035) | P3 | Network | The CLI lists all nodes for a check that the server makes too | Partly addressed |
| [CLI-036](#cli-036) | P3 | Cache | The CLI always uploads the module | Open |
| [CLI-037](#cli-037) | P3 | Disk I/O | The desktop deletes the old work folder before it shows a window | Open |
| [CLI-038](#cli-038) | P3 | Cache | The gateway turns off caching for the assets of the dashboard | Open |
| [CLI-040](#cli-040) | P3 | CPU | The bench measures one image task, once | Open |
| [CLI-041](#cli-041) | P3 | Memory | `as_completed` downloads every output before it gives the first | Open |
| [CLI-042](#cli-042) | P3 | CPU | Error reports start a thread and an HTTP client in each short CLI command | Open |
| [CLI-043](#cli-043) | P3 | Network | The window asks for the machine state each 2 s, also when it is hidden | Open |
| [CLI-044](#cli-044) | P4 | CPU | The cluster id and public key are computed for each request | Open |
| [CLI-045](#cli-045) | P4 | Disk I/O | The follower opens the log file again each second | Open |
| [CLI-046](#cli-046) | P4 | CPU | Each WebAssembly task makes its own memory mapping | Open |
| [CLI-047](#cli-047) | P4 | Network | The SDK looks for an existing job before each pure submit | Open |
| [CLI-048](#cli-048) | P4 | Disk I/O | The end-to-end test leaves its folder and waits fixed times | Open |
| [CLI-049](#cli-049) | P4 | Cache | The examples do not use the dependency cache | Open |
| [CLI-050](#cli-050) | P4 | CPU | Each running command is checked each 100 ms | Open |
| [INF-001](#inf-001) | P2 | CI cache | Actions cache is over its size limit | In an open pull request |
| [INF-002](#inf-002) | P2 | CI | Pull request CI compiles Rust from zero in every workflow | In an open pull request |
| [INF-003](#inf-003) | P3 | Infrastructure | Release time is set by the Intel macOS CLI build | In an open pull request |
| [INF-004](#inf-004) | P3 | Infrastructure | Windows installer builds the CLI again and ships an unused example module | Open |
| [INF-005](#inf-005) | P2 | Build | No release profile for the shipped binary | Open |
| [INF-006](#inf-006) | P3 | Infrastructure | Image is published for linux/amd64 only | Open |
| [INF-007](#inf-007) | P4 | Infrastructure | Most of the image is the base system | Open |
| [INF-008](#inf-008) | P2 | Reliability | No container health check; platform probe is liveness only | Open |
| [INF-011](#inf-011) | P2 | Memory | Default limits are large for a small machine and examples set no resource limit | Open |
| [INF-012](#inf-012) | P3 | Infrastructure | Toolchain is not pinned in one place | Open |
| [INF-013](#inf-013) | P3 | Infrastructure | Desktop release compiles and runs the full test suite in release mode before bundling | Open |
| [INF-014](#inf-014) | P4 | Infrastructure | Some jobs have no timeout | Open |
| [INF-015](#inf-015) | P2 | Dependencies | Wasmtime runs with every default feature | Open |
| [INF-016](#inf-016) | P3 | Dependencies | One binary carries the server, the agent and the sandbox | Open |
| [INF-017](#inf-017) | P4 | Dependencies | Duplicate crate versions in lock files | Open |
| [INF-018](#inf-018) | P4 | Dependencies | Unused `serde` dependency in the CLI, and an image codec for a test-data command | Open |
| [INF-019](#inf-019) | P4 | Dependencies | Desktop is a separate workspace with its own lock | Open |
| [INF-022](#inf-022) | P3 | Packaging | AppImage is more than five times the deb | Open |
| [INF-025](#inf-025) | P3 | Observability | Logs are unstructured print statements | Open |
| [INF-026](#inf-026) | P3 | Observability | Release builds may send stacks without names or lines | Open |
| [INF-027](#inf-027) | P2 | Observability | Request sampling spends most of its data on polling routes | Open |
| [INF-028](#inf-028) | P3 | Observability | Only status 500 is reported, and reports may group together | Open |
| [INF-029](#inf-029) | P4 | CPU | Instrumentation allocates per request even without a Sentry project | Open |
| [INF-030](#inf-030) | P4 | Observability | Reports are dropped silently when the sender is busy | Open |

## Server and shared core

### SRV-001

**One mutex protects the state of every cluster**

- **Severity:** P1 High
- **Category:** Concurrency
- **Location:** `server/src/lib.rs:42-62`
- **Function:** Shared::lock
- **State:** Open
- **Pull request:** None

Current code:

```rust
store: Mutex<Store>,

fn lock(&self) -> MutexGuard<'_, Store> { self.store.lock()... }
```

- **Evidence:** Proven by code (the serialisation); needs benchmark (the wait time). Every request, heartbeat, gRPC look, claim, log chunk and the reaper of every cluster take this lock. It is a std mutex, so a waiting task blocks its tokio runtime thread.
- **Root cause:** The store is one value with cross-cluster sums, so it can only be locked whole.
- **Complexity now:** One critical section at a time on the server, whatever the number of cores. The wait of a request grows with the work of all clusters.
- **Complexity after:** One critical section at a time per cluster. A lookup in the outer map is O(1).
- **Impact:** CPU: added cores do not raise the rate of state changes. Memory: none. Scalability: this is the ceiling of one server, and one large cluster slows the others.
- **Proposed fix:** Hold `RwLock<HashMap<String, Arc<Mutex<Cluster>>>>` and keep the server totals in atomics.

```rust
let cluster = app.clusters.read().get(&id).cloned().ok_or(NO_CLUSTER)?;
let mut cluster = cluster.lock();
```

- **Risk:** High: the order in the journal, the server totals and the removal of empty clusters depend on the single lock today.
- **Effort:** Large (1 to 2 weeks of work)
- **Validation:** Histogram of the lock wait and hold time, before and after, with 1, 10 and 100 active clusters. Keep the persistence tests green.
- **Confidence:** High

### SRV-002

**Each change adds up the sizes of the whole cluster again**

- **Severity:** P1 High
- **Category:** Algorithm
- **Location:** `shared/core/src/state/cluster.rs:45-51`
- **Function:** Cluster::recount
- **State:** In an open pull request
- **Pull request:** #297 (open); #312 (open) builds on it

Current code:

```rust
self.bytes = modules + workflows + self.tasks.values().map(Task::size).sum::<u64>();
```

- **Evidence:** Proven by code; needs benchmark (share of the CPU time). Called from lease.rs, queue.rs, cleanup.rs, files.rs, modules.rs, advance.rs, create.rs, members.rs and release.rs, for each submission, completion, log chunk and reap.
- **Root cause:** The total is derived from scratch and is not kept with the change.
- **Complexity now:** Time O(tasks + modules + workflows + files) per change; n submissions cost O(n^2). Space O(1).
- **Complexity after:** Time O(1) per change, O(n) for n submissions. Space O(1).
- **Impact:** CPU: grows with retained history, not with open work, and is spent under the store lock. Memory: none.
- **Proposed fix:** Keep a running total that insert, replace and remove update.

```rust
self.bytes = self.bytes + new.size() - old.size();
```

- **Risk:** Medium: a missed update makes the total drift. Assert the total against a full sum in debug builds.
- **Effort:** Small (already written in #297)
- **Validation:** Benchmark submission and completion at 100, 1,000 and 2,000 retained tasks.
- **Confidence:** High

### SRV-003

**The reaper scans every cluster under the global lock each second**

- **Severity:** P1 High
- **Category:** Workers
- **Location:** `server/src/lib.rs:187-195`, `shared/core/src/state/release.rs:12-33`, `shared/core/src/jobs/lease.rs:143-182`, `shared/core/src/jobs/cleanup.rs:33-64`, `shared/core/src/artifacts/modules.rs:53-87`
- **Function:** Store::reap, Cluster::reap
- **State:** Partly addressed
- **Pull request:** #297 (open) removes the recount and the storage sums only

Current code:

```rust
cleaned.lock().reap();

for cluster in self.clusters.values_mut() { cluster.reap(&self.limits); }
while self.release(limits.retention) {}
```

- **Evidence:** Proven by code; needs benchmark (the length of the stop). The lock is taken once for all clusters. For each cluster the loop scans all tasks for lost leases, groups all tasks by job, looks for unused modules and files, and recounts, even when nothing is old enough. Each pass of `release` removes one item and starts again.
- **Root cause:** Expiry is found by search, and `JobStat.updated` is not used to order the jobs.
- **Complexity now:** Time O(C x (T + M + F)) per second for C clusters; K expired jobs cost O(K x T). Space O(J) for the temporary map.
- **Complexity after:** Time O(E log T) for E expired items per pass, O(1) when nothing expires. Space O(T) for the ordered index.
- **Impact:** CPU: a constant cost each second on an idle server. Latency: one long stop of all requests per second.
- **Proposed fix:** Keep a `BTreeSet<(Instant, TaskId)>` of leases and one of finished jobs, take one cluster per lock hold, and run retention every 30 s.

```rust
while let Some(first) = self.leases.first().filter(|l| l.0 < now) { ... }
```

- **Risk:** Medium: every change of a lease must move its entry.
- **Effort:** Medium (3 to 4 days of work)
- **Validation:** Time of each reap in a histogram, with 1, 100 and 1,000 clusters of 2,000 tasks.
- **Confidence:** High

### SRV-004

**A claim scans every task three times**

- **Severity:** P1 High
- **Category:** Queue
- **Location:** `shared/core/src/jobs/lease.rs:45-82`, `shared/core/src/accounts/application.rs:157-190`
- **Function:** Cluster::claim, loads, held
- **State:** In an open pull request
- **Pull request:** #297 and #312 (open) limit the scans to pending and running tasks

Current code:

```rust
let loads = self.loads();
let held = self.held();
let (id, task) = self.tasks.iter_mut().find(|(_, task)| task.claimable() && ...)?;
```

- **Evidence:** Proven by code; needs benchmark (claims per second). `loads` visits all tasks, `held` visits all tasks when the cluster has applications, and `find` walks from the oldest retained task, finished ones included. Each idle slot repeats it at least once per second.
- **Root cause:** One map holds pending, running and finished tasks with no index by state.
- **Complexity now:** Time O(T) per claim for T retained tasks; O(slots x T) per second when idle. Space O(agents).
- **Complexity after:** Time O(P) in the worst case for P pending tasks, O(1) for the loads. Space O(P + L) for the index.
- **Impact:** CPU: spent under the store lock and grows with history. Scalability: more nodes raise the cost although the work does not grow.
- **Proposed fix:** Keep `pending: BTreeSet<TaskId>` and a load per agent that changes with the lease.

```rust
for id in &self.pending { let task = &self.tasks[id]; ... }
```

- **Risk:** Medium: every state change must pass through one function.
- **Effort:** Medium (written in #297 and #312)
- **Validation:** Claims per second with 50 nodes, 100 pending and 2,000 finished tasks.
- **Confidence:** High

### SRV-005

**The whole state, with every byte of the files, is loaded at start and stays in memory**

- **Severity:** P1 High
- **Category:** Database
- **Location:** `server/src/database.rs:54-209`
- **Function:** load
- **State:** Open
- **Pull request:** None. #286 (open) changes the driver code, not this design

Current code:

```sql
SELECT cluster_id, sha, data, used_at FROM modules
SELECT ... data FROM blobs
```

- **Evidence:** Proven by code; needs benchmark (the start time). Ten SELECT statements without WHERE, LIMIT or cursor fill the maps. The database is read only at start, and memory is the only source of the answers.
- **Root cause:** The database is a journal of the memory, not a store that the server queries.
- **Complexity now:** Time and space O(rows + bytes) at start; space O(rows + bytes) for the life of the process.
- **Complexity after:** Time and space O(open work + metadata) at start; files and history are read on demand.
- **Impact:** Memory: the size of the retained data bounds the server. Availability: the start gets longer with the data, and one server serves at a time, so that time is an outage.
- **Proposed fix:** Load open tasks and metadata first, read files by key on demand with a bounded cache, and page the history from SQL.

```sql
SELECT data FROM blobs WHERE cluster_id = $1 AND task_id = $2 AND name = $3
```

- **Risk:** High: answers that never waited on the database start to wait on it.
- **Effort:** Large (2 to 3 weeks of work)
- **Validation:** Start time and resident memory with 1e3, 1e5 and 1e6 rows and with 1 GiB of files.
- **Confidence:** High

### SRV-006

**PostgreSQL waits for each statement of a transaction**

- **Severity:** P1 High
- **Category:** Database
- **Location:** `server/src/database/postgres.rs:156-166`
- **Function:** write
- **State:** In an open pull request
- **Pull request:** #286 (open)

Current code:

```rust
transaction.execute(statement.sql, &values).await?;
```

- **Evidence:** Proven by code; needs benchmark (no timing was measured, neither here nor in #286). The statement text is prepared and executed one at a time, and each answer is awaited before the next statement leaves.
- **Root cause:** Statements are neither kept prepared nor sent ahead.
- **Complexity now:** About 2N round trips for N statements. Space O(1).
- **Complexity after:** About N / 64 round trips plus those of the transaction, by the window that #286 describes. Space bounded by the window (64 statements or 1 MiB).
- **Impact:** Latency: each round trip to the database is added to the commit, and all the requests of the group wait for it. CPU: the server parses the same text again.
- **Proposed fix:** Keep the prepared statements by text and poll the futures together.

```rust
let sent = statements.iter().map(|s| transaction.execute(&s.prepared, &s.values));
try_join_all(sent).await?;
```

- **Risk:** Low: the order in one connection is kept by the protocol.
- **Effort:** Small (written in #286)
- **Validation:** Commit time for 1, 64 and 256 changes at 0.2, 1 and 5 ms of network delay.
- **Confidence:** High

### SRV-007

**The application of a request is found by a scan of all clusters**

- **Severity:** P1 High
- **Category:** API
- **Location:** `shared/core/src/accounts/application.rs:261-267`, `server/src/auth.rs:71-84`
- **Function:** Store::application_of
- **State:** Open
- **Pull request:** None

Current code:

```rust
self.clusters.iter().find_map(|(id, cluster)| {
    let (name, _) = cluster.applications.iter().find(|(_, application)| application.digest == digest)?;
```

- **Evidence:** Proven by code; needs benchmark (time per request). Each request signed by an application runs this search under the store lock.
- **Root cause:** There is no index from the digest of the key to its application.
- **Complexity now:** Time O(total applications of the server) per request. Space O(1).
- **Complexity after:** Time O(1). Space O(total applications).
- **Impact:** CPU: the cost of one request grows with the number of customers. Scalability: it is paid inside the global lock.
- **Proposed fix:** Keep `HashMap<Digest, (ClusterId, Name)>`, changed on create, revoke, restore and removal of a cluster.

```rust
self.by_digest.get(digest).cloned()
```

- **Risk:** Low: four places change the index; one restore test covers the start.
- **Effort:** Small (1 day of work)
- **Validation:** Unit test on create, revoke and restore; benchmark with 10, 1,000 and 20,000 clusters.
- **Confidence:** High

### SRV-008

**Each task copies the whole file list of its project**

- **Severity:** P1 High
- **Category:** Algorithm
- **Location:** `shared/core/src/artifacts/files.rs:45-76,168-174`, `shared/core/src/jobs/queue.rs:102-104`, `shared/core/src/workflows/create.rs:75-80`
- **Function:** use_project
- **State:** Open
- **Pull request:** None

Current code:

```rust
let Some(files) = self.modules.get(sha).and_then(Module::files).cloned() else { ... };
if !files.iter().all(|file| self.modules.contains_key(file)) { return false; }
self.use_files(files.iter().chain([&sha.to_string()]));
```

- **Evidence:** Proven by code; needs benchmark (time and allocations). A submission, and each stage of a workflow, calls it for its project. A project may hold 10,000 files. The first read also parses the JSON of the project under the lock.
- **Root cause:** The set is owned by value and there is no mark for a project that was checked a moment ago.
- **Complexity now:** Time O(files) with three passes and an allocation per name, per task: O(tasks x files) for a job. Space O(files) temporary.
- **Complexity after:** Time O(1) for a project marked recently, O(files) once per period. Space O(1).
- **Impact:** CPU: many allocations under the global lock. Memory: one temporary copy of all names per task.
- **Proposed fix:** Keep `Arc<HashSet<String>>` and skip the walk while the project was marked inside the FRESH period.

```rust
if project.marked.elapsed() < FRESH { return Ok(()); }
```

- **Risk:** Medium: retention of the files must respect the mark of the project.
- **Effort:** Small (2 days of work)
- **Validation:** Submission of 2,000 tasks with one project of 10,000 files; count allocations.
- **Confidence:** High

### SRV-009

**One event wakes every waiting node of the cluster**

- **Severity:** P2 Medium
- **Category:** Queue
- **Location:** `shared/core/src/jobs/lease.rs:323`, `shared/core/src/jobs/queue.rs:54`, `shared/core/src/jobs/cleanup.rs:81`, `shared/core/src/workflows/advance.rs:112`, `shared/core/src/nodes/members.rs:74,107,117,328`, `shared/core/src/accounts/application.rs:316`, `server/src/leases.rs:45-76`
- **Function:** notify_waiters, next_task
- **State:** Partly addressed
- **Pull request:** #312 (open): one lock instead of two, and a completion wakes only when work is pending

Current code:

```rust
wake.notify_waiters();
```

- **Evidence:** Proven by code; needs benchmark (empty claims per task). Each woken waiter takes the lock in `known` and again in `claim`. One new task gives work to one of them.
- **Root cause:** One Notify per cluster and no match between a task and a waiter.
- **Complexity now:** Time O(waiters x T) per event.
- **Complexity after:** Time O(T) for one waiter, or O(matching waiters).
- **Impact:** CPU: bursts under the lock after each event. Scalability: cost per task grows with the number of nodes.
- **Proposed fix:** Wake as many waiters as there are new claimable tasks, with a second wake when the woken node refuses the task.

```rust
for _ in 0..created { wake.notify_one(); }
```

- **Risk:** Medium: a lost wake delays a task, so keep the slow poll as a safety net.
- **Effort:** Medium (3 days of work)
- **Validation:** Count claims that return nothing per task given, with 50 waiting nodes.
- **Confidence:** High

### SRV-010

**Waiting nodes and streams poll each second**

- **Severity:** P2 Medium
- **Category:** Workers
- **Location:** `server/src/leases.rs:75`, `server/src/grpc.rs:36,209-229,249`
- **Function:** next_task, look
- **State:** Partly addressed
- **Pull request:** #312 (open) makes each pass cheaper; the poll stays

Current code:

```rust
tokio::time::timeout(remaining.min(Duration::from_secs(1)), notified).await;
```

- **Evidence:** Proven by code; needs benchmark (idle CPU). Each free slot runs a full claim per second. Each open stream takes the registry lock and the store lock per second to see a revocation.
- **Root cause:** A delayed retry and a revocation have no event of their own, so they are found by polling.
- **Complexity now:** O(slots x T + streams) per second with no work to do.
- **Complexity after:** O(1) per real event; no idle cost.
- **Impact:** CPU: idle load grows with the fleet. Battery and network of the nodes: not affected, the poll is inside the server.
- **Proposed fix:** Sleep until the earliest `retry_at` of the cluster, and send revocations on a watch channel.

```rust
sleep_until(cluster.next_retry().unwrap_or(deadline))
```

- **Risk:** Medium: a missed event becomes a wait until the deadline (25 s).
- **Effort:** Medium (3 days of work)
- **Validation:** CPU of an idle server with 0, 100 and 2,000 connected nodes.
- **Confidence:** High

### SRV-011

**Tasks that no free node can take are examined by each claim**

- **Severity:** P2 Medium
- **Category:** Queue
- **Location:** `shared/core/src/nodes/placement.rs:171-191,305-326`, `shared/core/src/jobs/lease.rs:74-82`
- **Function:** yields, refusals
- **State:** Partly addressed
- **Pull request:** #312 (open) leaves finished tasks out; the comparison stays

Current code:

```rust
&& !yields(&self.agents, &loads, agent_id, &task.spec, task.waited())
```

- **Evidence:** Proven by code; needs benchmark (claim time). The search starts at the oldest task. A task for a label that no free node has is compared again by each claim, and `yields` compares it with all the nodes.
- **Root cause:** Tasks are not grouped by what they need.
- **Complexity now:** Time O(P x N x labels) in the worst case per claim.
- **Complexity after:** Time O(G + N) for G distinct requirement groups.
- **Impact:** CPU: a queue of unplaceable work slows the placement of the rest.
- **Proposed fix:** Group pending tasks by a hash of their requirements and test each group once per claim.

```text
BTreeMap<Signature, VecDeque<TaskId>>
```

- **Risk:** Medium: the order between groups must stay the order of the ids.
- **Effort:** Medium (4 days of work)
- **Validation:** Claim time with 1,000 unplaceable tasks before one placeable task.
- **Confidence:** High

### SRV-012

**Only one server can be active**

- **Severity:** P2 Medium
- **Category:** Architecture
- **Location:** `server/src/database/postgres.rs:18,96-143,168-182`
- **Function:** connect, generation check
- **State:** Open
- **Pull request:** None

Current code:

```rust
advisory lock plus a generation number, on one connection
```

- **Evidence:** Proven by code. A second server cannot serve while the first one holds the lock. The state is in the memory of the first.
- **Root cause:** Memory is the source of truth and there is no split by cluster.
- **Complexity now:** Capacity of one process; the takeover costs the full load of SRV-005.
- **Complexity after:** Capacity grows with the number of servers when each owns a part of the clusters.
- **Impact:** Scalability: vertical only. Availability: a restart or a deploy stops all clusters.
- **Proposed fix:** After SRV-001 and SRV-005, give each cluster an owner in the database and route by cluster.

```sql
UPDATE clusters SET owner = $1, generation = generation + 1 WHERE id = $2 AND ...
```

- **Risk:** High: two owners of a cluster would give a task twice.
- **Effort:** Very large (more than a month of work)
- **Validation:** Fail-over test with two servers, and a count of tasks given twice.
- **Confidence:** High

### SRV-013

**All writes pass through one ordered lane**

- **Severity:** P2 Medium
- **Category:** Database
- **Location:** `shared/core/src/journal.rs:196-208`, `server/src/database.rs:212-242`
- **Function:** Journal::saved
- **State:** Partly addressed
- **Pull request:** #286 (open) shortens each batch; the single order stays

Current code:

```rust
let _ = send.send(Message::Flush(done, origin()));
match wait.await { ... }
```

- **Evidence:** Proven by code; needs benchmark (p99). A small completion waits behind the bytes of an upload from another cluster, because one writer applies messages in order.
- **Root cause:** There is one order for the server, although only the order inside a cluster matters.
- **Complexity now:** Wait O(bytes and changes ahead in the server).
- **Complexity after:** Wait O(changes ahead in the cluster).
- **Impact:** Latency: large files raise the answer time of small requests.
- **Proposed fix:** Write files on a second connection before the row that names them, or give each cluster its own order.

```rust
journal.files.send(blob).await?; journal.rows.send(row);
```

- **Risk:** High: a row must never become durable before the file it names.
- **Effort:** Large (1 to 2 weeks of work)
- **Validation:** p99 of `complete` while another cluster uploads files of 64 MiB.
- **Confidence:** High

### SRV-014

**The depth and the age of the write journal are not visible**

- **Severity:** P2 Medium
- **Category:** Observability
- **Location:** `shared/core/src/journal.rs:180-193`, `server/src/database.rs:20-30`
- **Function:** Journal::record
- **State:** Open
- **Pull request:** None

Current code:

```rust
let _ = send.send(Message::Change(Box::new(change()), origin()));
```

- **Evidence:** Proven by code. No metric tells how many changes wait or how old the first one is. When the database is slow the delay shows only as slow requests.
- **Root cause:** The channel is seen as a detail of the implementation.
- **Complexity now:** No measure today.
- **Complexity after:** O(1) per message for one counter and one gauge.
- **Impact:** Operation: the cause of a slow server cannot be told from the outside.
- **Proposed fix:** Count changes and bytes in flight, and export them with the age of the oldest.

```rust
journal.pending_bytes.fetch_add(change.size(), Relaxed);
```

- **Risk:** Low.
- **Effort:** Small (1 day of work)
- **Validation:** Stop the database in a test and read the gauge.
- **Confidence:** High

### SRV-015

**A new task writes three rows, and one of them is always the same**

- **Severity:** P2 Medium
- **Category:** Database
- **Location:** `server/src/database/statement.rs:20-22,71,95,130,155,171-205`
- **Function:** statements of NewTask, ensure_cluster
- **State:** Partly addressed
- **Pull request:** #286 (open) cuts the round trips, not the number of statements

Current code:

```rust
clusters upsert (next_task), jobs insert, tasks insert
```

- **Evidence:** Proven by code; needs benchmark (time). A job of 2,000 tasks sends 6,000 statements, 2,000 of them rewriting one row of `clusters`. `ensure_cluster` precedes most other writes too.
- **Root cause:** Each change becomes SQL alone, with no view of its neighbours in the batch.
- **Complexity now:** 3N statements for N tasks.
- **Complexity after:** About N / R + 2 statements for R rows per statement.
- **Impact:** Database: write volume and dead versions of one row in PostgreSQL. Latency of the commit.
- **Proposed fix:** Send the counter once per transaction and insert the tasks as arrays.

```sql
INSERT INTO tasks (...) SELECT * FROM unnest($1::text[], $2::bigint[], $3::jsonb[])
```

- **Risk:** Medium: SQLite has no unnest, so the two dialects differ.
- **Effort:** Medium (4 days of work)
- **Validation:** Count statements per batch in a test; time a job of 2,000 tasks.
- **Confidence:** High

### SRV-016

**Files are stored in the rows of the main database**

- **Severity:** P2 Medium
- **Category:** Database
- **Location:** `server/src/database/postgres.sql:96-104`, `server/src/database/statement.rs:290-292`
- **Function:** table blobs, DropJob
- **State:** Open
- **Pull request:** None

Current code:

```rust
data BYTEA; DELETE FROM jobs ... with a cascade to tasks and blobs
```

- **Evidence:** Proven by code; needs benchmark (time). An input or output of up to 64 MiB is one value. The removal of a job removes all of its files in one statement, on the only writer.
- **Root cause:** The database is the only storage of the server.
- **Complexity now:** Write and backup volume O(bytes of files); one delete O(files of the job).
- **Complexity after:** Rows O(1) per file; bytes in object storage or in a local folder.
- **Impact:** Database size, backup time and vacuum follow the files. The writer stops during a large delete.
- **Proposed fix:** Keep the digest and the size in the row and the bytes in storage by digest; delete in pages.

```sql
DELETE FROM blobs WHERE ctid IN (SELECT ctid FROM blobs WHERE ... LIMIT 500)
```

- **Risk:** High: two stores need a clean-up of orphans.
- **Effort:** Large (2 weeks of work)
- **Validation:** Time of DropJob with 1, 100 and 2,000 files; size of the WAL.
- **Confidence:** High

### SRV-017

**The request key is searched in every task**

- **Severity:** P2 Medium
- **Category:** Idempotency
- **Location:** `shared/core/src/jobs/queue.rs:62-76`, `shared/core/src/workflows/create.rs:39-53`, `shared/core/src/state/request.rs:10-16`
- **Function:** Store::task_of_request, Store::workflow_of_request, same
- **State:** Open
- **Pull request:** None

Current code:

```rust
.find(|(_, task)| task.spec.request_key.as_deref() == Some(key) && task.spec.application == spec.application)
```

- **Evidence:** Proven by code; needs benchmark (time). Every submission with a key visits all retained tasks under the lock. A hit serialises both specs.
- **Root cause:** No index by key.
- **Complexity now:** Time O(T) per submission, O(n^2) for n of them.
- **Complexity after:** Time O(1) per submission. Space O(keys).
- **Impact:** CPU under the global lock, on the path that clients are told to use for safe repetition.
- **Proposed fix:** Keep `HashMap<(Option<Name>, Key), TaskId>` and a digest of the spec.

```rust
if let Some(id) = self.keys.get(&(application, key)) { ... }
```

- **Risk:** Low: remove the entry with the task.
- **Effort:** Small (1 day of work)
- **Validation:** Submit 2,000 tasks with keys; time each one.
- **Confidence:** High

### SRV-018

**A workflow stage without room repeats its hand-over each second**

- **Severity:** P2 Medium
- **Category:** Workflows
- **Location:** `shared/core/src/workflows/advance.rs:141-178`, `shared/core/src/artifacts/handover.rs:22-92`
- **Function:** Store::start, hand_over
- **State:** Open
- **Pull request:** None

Current code:

```rust
let sent = self.hand_over(id, name, workflow, stage).and_then(|project| {
    let mut tasks = workflow.tasks(name, stage);
    ...
    self.queue_all(id, tasks, bytes).map_err(refused)
});
```

- **Evidence:** Proven by code; needs benchmark (time). When the next stage does not fit in the limits, its preparation (parse the project, hash the outputs, sort, serialise, SHA-256, store) is thrown away and done again by the reaper each second and after each completion, under the lock.
- **Root cause:** The cheap check comes after the costly preparation.
- **Complexity now:** Time O(files + output bytes) per attempt, once per second until there is room or the workflow passes the retention.
- **Complexity after:** Time O(1) per attempt that has no room; the preparation runs once.
- **Impact:** CPU: a full cluster spends the most when it has the least room.
- **Proposed fix:** Check the room first and keep the prepared project in the workflow.

```rust
if !cluster.fits(stage.tasks()) { return Ok(Waiting); }
```

- **Risk:** Low.
- **Effort:** Small (2 days of work)
- **Validation:** Test that counts hand-overs while the cluster is full.
- **Confidence:** High

### SRV-019

**Each completion steps every open workflow**

- **Severity:** P2 Medium
- **Category:** Workflows
- **Location:** `shared/core/src/workflows/advance.rs:68-138`, `shared/core/src/jobs/lease.rs:325`, `shared/core/src/workflows/workflow.rs:221-255`
- **Function:** advance, stage, failed_before
- **State:** Open
- **Pull request:** None. #297 (open) changes the map type of workflows, not the scan

Current code:

```rust
let open: Vec<String> = cluster.workflows.iter().filter(|(_, workflow)| !workflow.finished())...;
for name in open { self.advance_workflow(id, &name); }
```

- **Evidence:** Proven by code; needs benchmark (time). All stages of all open workflows are visited. `stage()` is a linear search and `failed_before` compares stages with stages.
- **Root cause:** There is no link from a job to its stage.
- **Complexity now:** Time O(W x V^2) in the worst case per completion, for W open workflows of V stages.
- **Complexity after:** Time O(1) to find the stage and O(its dependants) to advance.
- **Impact:** CPU under the lock, for work with no relation to the completed task.
- **Proposed fix:** Keep `HashMap<JobId, (WorkflowId, StageIndex)>` and a count of open dependencies per stage.

```rust
let Some(&(workflow, stage)) = self.stage_of.get(&job) else { return };
```

- **Risk:** Medium: cancel and restore must rebuild the link.
- **Effort:** Medium (3 days of work)
- **Validation:** Completion time with 0, 10 and 100 open workflows.
- **Confidence:** High

### SRV-020

**Each shard holds its own copy of the variables of its stage**

- **Severity:** P2 Medium
- **Category:** Memory
- **Location:** `shared/core/src/workflows/workflow.rs:315-332`
- **Function:** Workflow::tasks
- **State:** Open
- **Pull request:** None

Current code:

```rust
task.env = variables.clone();
```

- **Evidence:** Proven by code; needs benchmark (memory). The variables include outputs of earlier stages of up to 64 KiB. Each shard keeps one copy in memory and one in its database row.
- **Root cause:** The spec of a task owns its environment.
- **Complexity now:** Space O(shards x variables).
- **Complexity after:** Space O(variables + shards).
- **Impact:** Memory and write volume grow with the shards. The copies also count in the storage of the cluster.
- **Proposed fix:** Share the common part and add the variables of the shard at the claim.

```rust
struct Env { shared: Arc<BTreeMap<String, String>>, own: BTreeMap<String, String> }
```

- **Risk:** Medium: the stored format changes.
- **Effort:** Medium (3 days of work)
- **Validation:** Resident memory of a stage with 256 shards and 64 KiB of variables.
- **Confidence:** High

### SRV-021

**The room of the server is summed over all clusters on each write**

- **Severity:** P2 Medium
- **Category:** Algorithm
- **Location:** `shared/core/src/state/mod.rs:60-81`, `shared/core/src/jobs/queue.rs:163-185`
- **Function:** make_room, make_place
- **State:** Open
- **Pull request:** None. Checked in the code of #297 (open): the sum over the clusters stays

Current code:

```rust
let total: u64 = self.clusters.values().map(|cluster| cluster.bytes).sum();
```

- **Evidence:** Proven by code; needs benchmark (rate). Each submission, file and log chunk calls it. When a limit is reached, the loop releases one item, with a full search, and sums again.
- **Root cause:** The total of the server is not kept.
- **Complexity now:** Time O(C) per write, O(K x (C + T)) to free K items.
- **Complexity after:** Time O(1) per write, O(K log T) to free K items.
- **Impact:** CPU under the lock, and more of it for each new customer.
- **Proposed fix:** Keep the server totals next to the map, and in atomics after SRV-001.

```rust
self.total_bytes += extra;
```

- **Risk:** Low, with a debug assertion against the full sum.
- **Effort:** Small (1 day of work)
- **Validation:** Log chunks per second with 10 and 10,000 clusters.
- **Confidence:** High

### SRV-022

**The access check of a module or a project scans all tasks**

- **Severity:** P2 Medium
- **Category:** API
- **Location:** `shared/core/src/artifacts/modules.rs:37-50`, `shared/core/src/artifacts/files.rs:100-108`
- **Function:** Cluster::module, Cluster::project_files
- **State:** In an open pull request
- **Pull request:** #297 (open) checks only the open tasks

Current code:

```rust
self.tasks.values().any(|task| task.spec.project.as_deref() == Some(project) && self.leased_to(task, key))
```

- **Evidence:** Proven by code; needs benchmark (rate). Each download by a node looks for one of its leased tasks among all tasks.
- **Root cause:** There is no list of tasks per node.
- **Complexity now:** Time O(T) per download.
- **Complexity after:** Time O(tasks leased by the node).
- **Impact:** CPU under the lock when many nodes start together.
- **Proposed fix:** Keep the set of leased tasks per node.

```rust
self.leased_by[agent].iter().any(|id| self.tasks[id].spec.module == sha)
```

- **Risk:** Low.
- **Effort:** Small (1 day of work)
- **Validation:** Downloads per second with 2,000 retained tasks.
- **Confidence:** High

### SRV-023

**The list of nodes scans the tasks and the trust table for each node**

- **Severity:** P2 Medium
- **Category:** API
- **Location:** `shared/core/src/nodes/members.rs:175-251`, `shared/core/src/jobs/lease.rs:37-39`, `shared/core/src/nodes/trust.rs:98-113`
- **Function:** Cluster::nodes, running, reputation
- **State:** Partly addressed
- **Pull request:** #297 (open) cheapens the counts, #306 (open) adds `history=false`, #304 (open) compresses

Current code:

```rust
.map(|(id, agent)| (id, agent, agent.last_seen.elapsed().as_secs(), self.running(id)))
reputation: self.reputation(&agent.key),
```

- **Evidence:** Proven by code; needs benchmark (time and bytes). The answer also carries 60 usage samples per node. The page of the nodes asks for it again and again. The reaper calls `running` too, but only for nodes that were silent for long.
- **Root cause:** Counts per node are derived for each answer.
- **Complexity now:** Time O(N x (T + trust)). Payload O(60 x N).
- **Complexity after:** Time O(N). Payload O(N) without the history.
- **Impact:** CPU under the lock for each viewer; network for each refresh.
- **Proposed fix:** Keep the load per node (SRV-004) and trust as a nested map.

```text
HashMap<NodeKey, HashMap<ModuleSha, Trust>>
```

- **Risk:** Low.
- **Effort:** Small (2 days of work)
- **Validation:** Time and size of the answer with 50 nodes and 2,000 tasks.
- **Confidence:** High

### SRV-024

**Reading a job scans all tasks and returns all of its tasks**

- **Severity:** P2 Medium
- **Category:** API
- **Location:** `shared/core/src/jobs/view.rs:16-45,143-161`
- **Function:** job_info, recent_jobs
- **State:** Partly addressed
- **Pull request:** #306 (open) adds `compact=true`; checked in its code: `job_info` still scans all tasks. #304 (open) compresses

Current code:

```rust
self.tasks.iter().filter(|(_, task)| task.spec.job_id == id)
```

- **Evidence:** Proven by code; needs benchmark (time and bytes). `JobStat.tasks` already holds the ids. `recent_jobs` repeats the scan for up to 10 jobs. The answer has no pages.
- **Root cause:** The id list of the job is not used by the view.
- **Complexity now:** Time O(T) per read, O(10 x T) for the list. Payload O(tasks of the job).
- **Complexity after:** Time O(tasks of the job). Payload O(page).
- **Impact:** CPU under the lock and bytes on the network, on the path that clients poll.
- **Proposed fix:** Read by the ids of the job, page with a cursor, and answer 304 when nothing changed.

```rust
stat.tasks.iter().filter_map(|id| self.tasks.get(id))
```

- **Risk:** Low.
- **Effort:** Small (2 days of work)
- **Validation:** Time and size of the answer for a job of 2,000 tasks.
- **Confidence:** High

### SRV-025

**A log chunk moves the buffer and wakes every reader of the cluster**

- **Severity:** P2 Medium
- **Category:** Streaming
- **Location:** `shared/core/src/jobs/lease.rs:256-288`, `shared/core/src/jobs/live.rs:4,49-65`, `server/src/logs.rs:43-89`
- **Function:** append_log
- **State:** Partly addressed
- **Pull request:** #297 (open) removes the recount only

Current code:

```rust
task.live.append(offset, bytes);
held.recount();
held.readers.wake.notify_waiters();
```

- **Evidence:** Proven by code; needs benchmark (rate). A full buffer drops its first bytes with `drain`, which moves up to 64 KiB. All readers of the cluster wake and take the lock, whatever the task they follow.
- **Root cause:** One Notify per cluster and a flat vector as a window.
- **Complexity now:** Time O(64 KiB + T + readers) per chunk.
- **Complexity after:** Time O(chunk + readers of the task).
- **Impact:** CPU under the lock, in proportion to the output of the tasks.
- **Proposed fix:** Use a `VecDeque<u8>` and one Notify per followed task.

```rust
if let Some(wake) = self.followers.get(&id) { wake.notify_waiters(); }
```

- **Risk:** Low.
- **Effort:** Small (2 days of work)
- **Validation:** Chunks per second with 20 noisy tasks and 60 readers.
- **Confidence:** High

### SRV-026

**A download of project files is packed whole before the first byte**

- **Severity:** P2 Medium
- **Category:** API
- **Location:** `server/src/files.rs:78-102`
- **Function:** read_files
- **State:** Open
- **Pull request:** None. #304 (open) touches the same path for compression

Current code:

```rust
Ok(pack(&files))
```

- **Evidence:** Proven by code; needs benchmark (peak memory). All the files asked for are copied into one new buffer on a runtime thread, although each is already held as shared `Bytes`.
- **Root cause:** The batch format is built as one value.
- **Complexity now:** Time and space O(bytes of the answer) per request.
- **Complexity after:** Space O(1) per request beyond the shared files; first byte at once.
- **Impact:** Memory: one copy per download that runs. Latency: other tasks of the thread wait during the copy.
- **Proposed fix:** Answer with a stream of the header and the shared parts.

```rust
Body::from_stream(iter(parts).map(Ok::<Bytes, Infallible>))
```

- **Risk:** Low: the bytes on the wire do not change.
- **Effort:** Small (1 day of work)
- **Validation:** Peak memory with 20 downloads of 16 MiB.
- **Confidence:** High

### SRV-027

**Large JSON is parsed on the runtime threads and partly under the lock**

- **Severity:** P2 Medium
- **Category:** Concurrency
- **Location:** `server/src/tasks.rs:42`, `server/src/workflows.rs:17`, `server/src/files.rs:66`, `shared/core/src/workflows/create.rs:56-123`
- **Function:** create task, workflow and project
- **State:** Open
- **Pull request:** None

Current code:

```rust
serde_json::from_slice(&body)
```

- **Evidence:** Proven by code; needs benchmark (p99). Bodies reach 1 MiB for a task, 8 MiB for a workflow and the upload limit for a project. `check`, `place` and the text of the workflow run while the store is locked.
- **Root cause:** Validation and change are one step.
- **Complexity now:** Time O(body) on a runtime thread and O(workflow) under the lock.
- **Complexity after:** Time O(body) on a blocking thread, and only the insert under the lock.
- **Impact:** Latency: other connections of the same thread wait.
- **Proposed fix:** Parse and check before the lock, on the blocking pool above 64 KiB.

```rust
let spec = spawn_blocking(move || parse(&body)).await??;
```

- **Risk:** Low: checks that depend on the state stay under the lock.
- **Effort:** Small (2 days of work)
- **Validation:** p99 of a heartbeat while workflows of 8 MiB arrive.
- **Confidence:** High

### SRV-028

**A lease given to a caller that left waits for its expiry**

- **Severity:** P2 Medium
- **Category:** Workers
- **Location:** `server/src/leases.rs:52-67`, `server/src/grpc.rs:127-140`, `shared/core/src/jobs/task.rs:224-239`
- **Function:** next_task
- **State:** Open
- **Pull request:** None

Current code:

```rust
cluster.claim(agent_id) ... app.journal.saved().await?; return Ok(assignment);
```

- **Evidence:** Proven by code; needs benchmark (how often it happens). The task is leased before the answer is delivered. When the connection ends in between, the task waits for the lease and the grace (30 s + 30 s) and a loss is counted. Three losses quarantine it.
- **Root cause:** There is no confirmation that the node received the assignment.
- **Complexity now:** Up to 60 s of delay per lost answer.
- **Complexity after:** One heartbeat (10 s) or less.
- **Impact:** Throughput on poor networks; false quarantine of a healthy task.
- **Proposed fix:** Release the lease when the response is dropped, and compare the attempts that the node reports with its leases.

```rust
let guard = Release::new(&app, id, attempt); ... guard.delivered();
```

- **Risk:** Medium: a late release must not end an attempt that did start.
- **Effort:** Medium (3 days of work)
- **Validation:** Test that closes the connection between the claim and the answer.
- **Confidence:** High

### SRV-029

**A restart counts a loss for every running task**

- **Severity:** P2 Medium
- **Category:** Workers
- **Location:** `shared/core/src/state/restore.rs:108-129`
- **Function:** requeue_interrupted
- **State:** Open
- **Pull request:** None

Current code:

```rust
task.lose("the server restarted while the task was running", Duration::ZERO);
```

- **Evidence:** Proven by code. Three restarts during one long task reach the limit of losses, unless the retry budget of the task is larger. The tests in `server/tests/persistence.rs` and `server/tests/retries.rs` assert this today, so it is intended behaviour.
- **Root cause:** The restored server cannot tell a lost node from its own restart.
- **Complexity now:** Work repeated O(running tasks) per restart.
- **Complexity after:** O(tasks whose node did not return).
- **Impact:** Every deploy of the server repeats the running work of all clusters.
- **Proposed fix:** Keep the lease for one grace period after the start and let the node confirm its attempt.

```rust
Status::Leased { expires: now + LEASE + grace, .. }
```

- **Risk:** Medium: changes intended behaviour and its tests; a late result needs the attempt id.
- **Effort:** Medium (4 days of work)
- **Validation:** Restart test with a running node: the attempt must finish once.
- **Confidence:** High

### SRV-030

**The queue has one order, without shares or priorities**

- **Severity:** P2 Medium
- **Category:** Queue
- **Location:** `shared/core/src/jobs/lease.rs:74`
- **Function:** Cluster::claim
- **State:** Open
- **Pull request:** None

Current code:

```rust
self.tasks.iter_mut().find(...)
```

- **Evidence:** Proven by code. The map is ordered by id, so a job of 2,000 tasks goes before a later job of one task. Only the limits of an application hold tasks back.
- **Root cause:** The queue is the map of the tasks.
- **Complexity now:** Wait of a small job O(tasks before it).
- **Complexity after:** Wait O(active jobs) with a turn per job.
- **Impact:** Interactive work waits for bulk work. No effect between clusters.
- **Proposed fix:** Take turns between jobs, or between applications, and add an optional priority.

```rust
let job = self.turns.pop_front(); self.turns.push_back(job);
```

- **Risk:** Medium: users may count on the order of submission.
- **Effort:** Medium (4 days of work)
- **Validation:** Wait time of a one-task job sent after a job of 2,000 tasks.
- **Confidence:** High

### SRV-031

**Tasks are submitted one request at a time**

- **Severity:** P2 Medium
- **Category:** API
- **Location:** `server/src/tasks.rs:37-81`
- **Function:** create_task
- **State:** Open
- **Pull request:** None

Current code:

```text
POST /v1/tasks takes one task; `ready` is a second request
```

- **Evidence:** Proven by code; needs benchmark (time). Each request pays for its signature, the lock and a durable commit.
- **Root cause:** There is no endpoint for a group of tasks outside workflows.
- **Complexity now:** N to 2N requests, locks and commit waits for N tasks.
- **Complexity after:** One request and one commit for a group.
- **Impact:** Submission time of a wide job follows the round trip, not the work.
- **Proposed fix:** Add an endpoint for a list of specs with one request key.

```text
POST /v1/jobs {"request_key": "...", "tasks": [ ... ]}
```

- **Risk:** Low: the old endpoint stays.
- **Effort:** Medium (4 days of work)
- **Validation:** Time to submit 100 and 2,000 tasks at 1, 20 and 100 ms of network delay.
- **Confidence:** High

### SRV-032

**The server has no metrics for its own bottlenecks**

- **Severity:** P2 Medium
- **Category:** Observability
- **Location:** `server/src/routes.rs:82-104`
- **Function:** root handler, trace layer
- **State:** Open
- **Pull request:** None
- **Merged id:** INF-024

Current code:

```rust
no histogram for lock wait, commit time, reap time or queue age; `/` does not look at the database
```

- **Evidence:** Proven by code. None of the costs of this audit can be read from a running server.
- **Root cause:** Only requests and errors are reported.
- **Complexity now:** No measure today.
- **Complexity after:** O(1) per event.
- **Impact:** Every fix of this list lacks a base to compare with.
- **From INF-024:** Location: server/src/routes.rs; server/src/lib.rs:186-193. There is no metrics route or counter. Queue depth, task wait time, stored bytes, journal backlog, lock hold time, database write time, refused requests and connected nodes are not exposed or recorded over time. Saturation and regressions are found only by symptoms; no alert possible; limits cannot be tuned from data. Proposed there: Add an operator-only metrics endpoint (Prometheus text), off by default, with those gauges and histograms per route pattern, without per-user labels.
- **Proposed fix:** Record lock wait, lock hold, batch size, commit time, reap time, pending age and stream count, and expose a readiness check.

```rust
metrics.lock_wait.record(start.elapsed());
```

- **Risk:** Low: keep the labels free of names of clusters.
- **Effort:** Medium (3 days of work)
- **Validation:** Read the metrics during the load test of the audit.
- **Confidence:** High

### SRV-033

**One refused change makes the whole batch run again, one by one**

- **Severity:** P3 Low
- **Category:** Database
- **Location:** `server/src/database.rs:24,216,245-259`
- **Function:** write_all, save
- **State:** Partly addressed
- **Pull request:** #286 (open) bounds the bytes sent ahead, not the batch

Current code:

```rust
while inbox.recv_many(&mut messages, BATCH).await > 0 { ... }
for (index, change) in changes.chunks(1).enumerate() { ... }
```

- **Evidence:** Proven by code; needs benchmark (time). The limit counts changes, not bytes. After a refusal each change gets its own transaction, up to 256 of them.
- **Root cause:** There is no way to leave out only the refused change.
- **Complexity now:** Up to 256 commits after one refusal.
- **Complexity after:** O(log 256) transactions with a bisection, or one with savepoints.
- **Impact:** A slower commit for the requests that share the batch.
- **Proposed fix:** Split the batch in two until the refused change is alone, and bound the batch by bytes.

```rust
let (left, right) = batch.split_at(batch.len() / 2);
```

- **Risk:** Low.
- **Effort:** Small (1 day of work)
- **Validation:** Test with one bad change among 256; count the commits.
- **Confidence:** High

### SRV-034

**Some conditions of the writes have no index**

- **Severity:** P3 Low
- **Category:** Database
- **Location:** `server/src/database/statement.rs:56-61,146-148`, `server/src/database/postgres.sql`, `server/src/database/sqlite.sql:83`
- **Function:** ForgetSessions, ForgetNodes, DropModule
- **State:** Open
- **Pull request:** None

Current code:

```sql
DELETE FROM sessions WHERE cluster_id = $1
DELETE FROM sessions WHERE expires_at <= $1
DELETE FROM nodes WHERE seen_at <= $1
```

- **Evidence:** Proven by code (missing indexes); needs benchmark (gain). `sessions(expires_at)`, `sessions(cluster_id)` and `nodes(seen_at)` have no index in either schema. `trust (cluster_id, module)` is indexed in SQLite and not in PostgreSQL, where the cascade of a removed module has to scan the rows of the cluster.
- **Root cause:** The indexes follow the primary keys only, and the two schemas drifted.
- **Complexity now:** O(rows of the table) per sign-in or per new key.
- **Complexity after:** O(log n + removed rows).
- **Impact:** Not visible with thousands of rows; a full scan on the only writer with 1e6 or more.
- **Proposed fix:** Add the four indexes to both schemas where they are missing.

```sql
CREATE INDEX sessions_expires ON sessions (expires_at);
CREATE INDEX sessions_cluster ON sessions (cluster_id);
CREATE INDEX nodes_seen ON nodes (seen_at);
CREATE INDEX trust_module ON trust (cluster_id, module);
```

- **Risk:** Low: a little more write cost.
- **Effort:** Small (hours of work)
- **Validation:** EXPLAIN ANALYZE with 1e3, 1e5 and 1e7 rows.
- **Confidence:** High

### SRV-035

**SQLite builds each statement text again and keeps few prepared**

- **Severity:** P3 Low
- **Category:** Database
- **Location:** `server/src/database/sqlite.rs:124-132`
- **Function:** write
- **State:** Open
- **Pull request:** None

Current code:

```rust
prepare_cached(&statement.sql.replace('$', "?"))
```

- **Evidence:** Proven by code; needs benchmark (gain). Each execution allocates a new text. The default cache of rusqlite keeps 16 statements and the server uses about 25.
- **Root cause:** One SQL text serves both dialects and the cache size is the default.
- **Complexity now:** One allocation per statement and a new preparation after each eviction.
- **Complexity after:** No allocation and no eviction.
- **Impact:** CPU of the writer only.
- **Proposed fix:** Convert each text once and set the capacity.

```rust
connection.set_prepared_statement_cache_capacity(64);
```

- **Risk:** Low.
- **Effort:** Small (hours of work)
- **Validation:** Batch of 256 mixed changes, before and after.
- **Confidence:** High

### SRV-036

**Each step of a task writes its whole history again**

- **Severity:** P3 Low
- **Category:** Database
- **Location:** `shared/core/src/jobs/record.rs:33-51`, `server/src/database/statement.rs:206-254`, `shared/core/src/jobs/task.rs:19-20`
- **Function:** Task update
- **State:** Open
- **Pull request:** None

Current code:

```rust
events and votes are written as JSON on each update
```

- **Evidence:** Proven by code; needs benchmark (bytes). The JSON holds up to 32 events of up to 256 characters and all the votes.
- **Root cause:** The row is replaced, not extended.
- **Complexity now:** O(events) bytes per step, O(events^2) in the life of a task.
- **Complexity after:** O(1) per step with a table of events.
- **Impact:** Write volume and dead rows. The bound of 32 events limits it.
- **Proposed fix:** Append events to their own table, or write the JSON only when the task ends.

```sql
INSERT INTO task_events (cluster_id, task_id, at, text) VALUES ...
```

- **Risk:** Medium: migration.
- **Effort:** Medium (3 days of work)
- **Validation:** WAL bytes per finished task.
- **Confidence:** Medium

### SRV-037

**Each application description counts the running tasks again**

- **Severity:** P3 Low
- **Category:** API
- **Location:** `shared/core/src/accounts/application.rs:224-239`
- **Function:** describe_applications
- **State:** In an open pull request
- **Pull request:** #297 (open) visits only the running tasks

Current code:

```rust
self.applications.keys().filter_map(|name| self.describe_application(name)).collect()
```

- **Evidence:** Proven by code; needs benchmark (time). `describe_application` calls `active()`, which visits all tasks, for each of up to 100 applications.
- **Root cause:** The shared count is computed inside the loop.
- **Complexity now:** O(A x T) per read.
- **Complexity after:** O(A + T), or O(A) with kept counts.
- **Impact:** CPU under the lock when the page of applications is open.
- **Proposed fix:** Compute `active` once and pass it.

```rust
let active = self.active();
```

- **Risk:** Low.
- **Effort:** Small (hours of work)
- **Validation:** Unit test and a benchmark with 100 applications.
- **Confidence:** High

### SRV-038

**Filters of the history are applied by a scan**

- **Severity:** P3 Low
- **Category:** API
- **Location:** `shared/core/src/jobs/history.rs:154-214,570-605`
- **Function:** History::page
- **State:** Open
- **Pull request:** None

Current code:

```rust
self.order.range((low_page, high_page)).rev().filter(|key| matching(key)).take(limit + 1)
```

- **Evidence:** Proven by code; needs benchmark (time). A filter that matches little visits all jobs, and the filter by node visits the tasks. The page is limited to 100 rows.
- **Root cause:** Only the time of creation is indexed; state, node and name are tested job by job.
- **Complexity now:** O(J) per page, O(T) for the node filter.
- **Complexity after:** O(log n + page) from SQL.
- **Impact:** Small with the present limits; it prevents a longer history.
- **Proposed fix:** Page the history from the database with a keyset.

```sql
WHERE cluster_id = $1 AND id < $2 ORDER BY id DESC LIMIT 100
```

- **Risk:** Medium: depends on SRV-005.
- **Effort:** Medium
- **Validation:** The ignored test with 1,000,000 jobs already exists; run it.
- **Confidence:** High

### SRV-039

**Uploads grow their buffer step by step**

- **Severity:** P3 Low
- **Category:** Memory
- **Location:** `server/src/auth/body.rs:48-66`, `server/src/grpc.rs:277-295`
- **Function:** receive
- **State:** Open
- **Pull request:** None. #304 (open) changes the same code

Current code:

```rust
Vec::new() ... extend_from_slice ... shrink_to_fit()
```

- **Evidence:** Proven by code; needs benchmark (memory). The vector grows by doubling and is copied again at the end, although the length is often declared.
- **Root cause:** The declared length is not used for the capacity.
- **Complexity now:** O(log n) reallocations and a peak near two buffers.
- **Complexity after:** One allocation when the length is known.
- **Impact:** Transient memory during uploads.
- **Proposed fix:** Reserve the declared length, limited by the maximum of the route.

```rust
Vec::with_capacity(declared.min(limit))
```

- **Risk:** Low: the capacity must follow the reservation that already exists.
- **Effort:** Small (hours of work)
- **Validation:** Peak memory of one upload of 64 MiB.
- **Confidence:** Medium

### SRV-040

**The nonce store hashes and sums inside its lock**

- **Severity:** P3 Low
- **Category:** Concurrency
- **Location:** `shared/core/src/accounts/nonces.rs:30-40`
- **Function:** Nonces::accept
- **State:** Open
- **Pull request:** None

Current code:

```rust
let mut seen = self.lock();

if seen.values().map(HashSet::len).sum::<usize>() >= MAX_NONCES { ... }
let new = seen.entry(time).or_default().insert(digest(key, nonce));
```

- **Evidence:** Proven by code; needs benchmark (rate). Each signed request adds the sizes of all the buckets (one per second of validity) and computes a SHA-256 while it holds the lock.
- **Root cause:** No kept counter.
- **Complexity now:** O(buckets) per request plus one hash under the lock.
- **Complexity after:** O(1) under the lock.
- **Impact:** Contention on a lock that all signed requests take.
- **Proposed fix:** Hash first, then lock; keep the count.

```rust
let digest = hash(nonce); let mut held = self.lock(); held.count += 1;
```

- **Risk:** Low.
- **Effort:** Small (hours of work)
- **Validation:** Signed requests per second on 8 threads.
- **Confidence:** High

### SRV-041

**Owners are found by a scan, and the file mode writes all of them**

- **Severity:** P3 Low
- **Category:** Accounts
- **Location:** `shared/core/src/accounts/registry.rs:80-95,235-257,288-296`
- **Function:** find, add_owner, save
- **State:** Open
- **Pull request:** None

Current code:

```rust
nodes.owners.iter().find(|(_, owner)| owner.as_ref().is_some_and(|owner| owner.email == email))?
```

- **Evidence:** Proven by code; needs benchmark (time). Sign-in searches all owners. Without a database, each change writes the whole registry as JSON with the lock held.
- **Root cause:** No index by email; the file mode was made for one small cluster.
- **Complexity now:** O(owners) per sign-in; O(registry) per change in file mode.
- **Complexity after:** O(1) per sign-in.
- **Impact:** Small today; grows with the number of clusters.
- **Proposed fix:** Keep `HashMap<Email, ClusterId>`; write the file outside the lock.

```rust
self.by_email.get(email)
```

- **Risk:** Low.
- **Effort:** Small (1 day of work)
- **Validation:** Sign-in with 10 and 20,000 clusters.
- **Confidence:** High

### SRV-042

**A stop does not let the running requests end**

- **Severity:** P3 Low
- **Category:** Operations
- **Location:** `server/src/lib.rs:199-212`
- **Function:** serve
- **State:** Open
- **Pull request:** None
- **Merged id:** INF-010

Current code:

```rust
Ok(()) = stop => { let _ = journal.saved().await; Ok(()) }
```

- **Evidence:** Proven by code. The journal is saved but open requests and streams are cut. Nodes learn of it by a broken connection.
- **Root cause:** `with_graceful_shutdown` is not used.
- **Complexity now:** All requests in flight fail at each deploy.
- **Complexity after:** None fail inside the drain time.
- **Impact:** Errors and repeated work at each deploy (see SRV-029).
- **From INF-010:** Location: server/src/lib.rs:89-96,100-113,198-207. Only `SignalKind::terminate` is handled. On stop, the serve future is dropped after `journal.saved()`, which has no time limit. The container runs the binary as PID 1. Requests in flight are cut on every upgrade; Ctrl+C does nothing for a foreground container, and outside a container it kills without the save step (acknowledged changes are already saved). Proposed there: Handle SIGINT too; use graceful shutdown with a deadline shorter than the 10 s Docker default, ending long polls.
- **Proposed fix:** Stop accepting, tell the streams to reconnect, wait up to 10 s, then save.

```rust
axum::serve(...).with_graceful_shutdown(stop)
```

- **Risk:** Low: long polls need their own end signal.
- **Effort:** Small (2 days of work)
- **Validation:** Stop the server under load and count failed requests.
- **Confidence:** High

### SRV-043

**The counters of an empty cluster are forgotten**

- **Severity:** P3 Low
- **Category:** Correctness
- **Location:** `shared/core/src/state/release.rs:31`, `shared/core/src/state/cluster.rs:57-63`, `shared/core/src/jobs/queue.rs:148-160`
- **Function:** Store::reap
- **State:** Open
- **Pull request:** None

Current code:

```rust
self.clusters.retain(|_, cluster| !cluster.empty());
```

- **Evidence:** Proven by code. A cluster without tasks, nodes and modules is removed from memory with its `next_task`. Its next task starts again from the first id and the counter in the database goes back.
- **Root cause:** `empty` does not consider the counters.
- **Complexity now:** Not a cost; ids repeat.
- **Complexity after:** Ids only grow.
- **Impact:** Links, logs and tools that name an old id may show new work.
- **Proposed fix:** Keep the counters apart, or read them from the database when the cluster returns.

```sql
next_task = GREATEST(clusters.next_task, excluded.next_task)
```

- **Risk:** Low.
- **Effort:** Small (1 day of work)
- **Validation:** Test: finish, expire, submit again, and compare the ids.
- **Confidence:** Medium

### SRV-044

**A repeated completion is answered with a conflict**

- **Severity:** P3 Low
- **Category:** Idempotency
- **Location:** `shared/core/src/jobs/lease.rs:301-303`, `server/src/worker/client.js:134-150`, `server/src/worker/agent.js:134-136`
- **Function:** complete
- **State:** Open
- **Pull request:** None

Current code:

```rust
if !task.leased(&completion.agent_id, completion.attempt_id) { return Err(NOT_LEASED); }
```

- **Evidence:** Proven by code. When the first answer is lost, the repetition of the same completion gets 409. The browser worker then reports a finished task as dropped.
- **Root cause:** The accepted attempt is not remembered as such.
- **Complexity now:** Not a cost.
- **Complexity after:** Not a cost.
- **Impact:** Wrong messages for the owner of the node; no work is lost.
- **Proposed fix:** Answer success when the same attempt was already accepted with the same result.

```rust
if task.settled_by(agent, attempt) { return Ok(()); }
```

- **Risk:** Low.
- **Effort:** Small (1 day of work)
- **Validation:** Send the same completion twice in a test.
- **Confidence:** High

### SRV-045

**A refused write leaves the memory ahead of the database**

- **Severity:** P3 Low
- **Category:** Correctness
- **Location:** `server/src/database.rs:231-238`
- **Function:** write_all
- **State:** Open
- **Pull request:** None

Current code:

```rust
for index in self.save(&changes).await? { refused.extend(origins[index]); }
```

- **Evidence:** Proven by code (how often it happens is not known). The state in memory has the change and the database does not. A restart brings the older state back.
- **Root cause:** Memory changes before the database confirms.
- **Complexity now:** Not a cost.
- **Complexity after:** Not a cost.
- **Impact:** Rare difference after a restart, difficult to explain.
- **Proposed fix:** Mark the cluster and write its present rows again in full.

```rust
journal.rewrite(cluster_id)
```

- **Risk:** Medium.
- **Effort:** Medium (3 days of work)
- **Validation:** Refuse one change in a test and compare both states after a restart.
- **Confidence:** Medium

### SRV-046

**Files of the worker page are sent whole on each visit**

- **Severity:** P3 Low
- **Category:** API
- **Location:** `server/src/worker.rs:35-45`
- **Function:** worker
- **State:** Partly addressed
- **Pull request:** #304 (open) compresses; the repeated transfer stays

Current code:

```rust
cache-control: no-cache
```

- **Evidence:** Proven by code. There is no ETag, so a browser cannot be told that its copy is still good.
- **Root cause:** The header asks for a check that the server cannot answer.
- **Complexity now:** O(size of the page) per visit.
- **Complexity after:** One small 304 per file.
- **Impact:** Network and start time of the browser worker.
- **Proposed fix:** Add an ETag from a digest made at build time.

```rust
(header::ETAG, asset.etag)
```

- **Risk:** Low.
- **Effort:** Small (hours of work)
- **Validation:** Second visit: bytes on the network.
- **Confidence:** High

### SRV-047

**Bodies are hashed twice on the runtime threads**

- **Severity:** P3 Low
- **Category:** CPU
- **Location:** `server/src/digest.rs:6-15`, `server/src/auth.rs:212-218`
- **Function:** digest
- **State:** Open
- **Pull request:** None

Current code:

```rust
Sha256::digest(&body) for the signature, and again for the content address
```

- **Evidence:** Proven by code; needs benchmark (gain). Bodies up to 64 KiB are hashed inline with the check of the signature; larger ones go to the blocking pool.
- **Root cause:** The digest of the signature is not passed on.
- **Complexity now:** Two passes over the body.
- **Complexity after:** One pass.
- **Impact:** CPU per upload. SHA-256 has hardware support on common servers, so the gain may be small.
- **Proposed fix:** Carry the digest in the request extensions.

```rust
request.extensions_mut().insert(BodyDigest(digest));
```

- **Risk:** Low.
- **Effort:** Small (1 day of work)
- **Validation:** Upload rate at 4 KiB, 64 KiB and 16 MiB.
- **Confidence:** Medium

### SRV-048

**Small repeated costs on the server**

- **Severity:** P4 Optional
- **Category:** Micro-optimisation
- **Location:** `shared/core/src/jobs/task.rs:19-20`, `server/src/routes.rs:86-99`, `shared/core/src/workflows/workflow.rs:221-255`
- **Function:** push of events, trace layer, workflow check
- **State:** Open
- **Pull request:** None

Current code:

```rust
events.remove(0)
```

- **Evidence:** Proven by code; needs benchmark (likely no gain). The list of 32 events is moved for each new one, each request builds label strings, and the check of a workflow compares stages in pairs. The forget loops run each second.
- **Root cause:** Simple code for small bounds.
- **Complexity now:** O(32) per event; O(V^2) for at most 256 stages.
- **Complexity after:** O(1) per event; O(V + E).
- **Impact:** Not expected to be visible.
- **Proposed fix:** Use a `VecDeque` for the events.

```rust
if events.len() == MAX { events.pop_front(); }
```

- **Risk:** Low.
- **Effort:** Small (hours of work)
- **Validation:** Profile first; do it only if it shows.
- **Confidence:** High

### SRV-049

**The browser worker downloads and hashes in sequence**

- **Severity:** P4 Optional
- **Category:** Browser worker
- **Location:** `server/src/worker/agent.js:204-231`, `server/src/worker/client.js:15-17,62-74`, `server/src/worker/wasi.js:469-494,535-539`
- **Function:** inputs, digest, path_open, fd_readdir
- **State:** Open
- **Pull request:** None

Current code:

```js
for (const name of assignment.input_names) {
  const bytes = await this.client.input(assignment.task_id, name);
```

- **Evidence:** Proven by code; needs benchmark (time). Inputs and the module are fetched one after the other. SHA-256 runs in JavaScript on the thread of the page. `fd_readdir` builds its list on each call.
- **Root cause:** Straight code, made for small tasks.
- **Complexity now:** Sum of the download times; O(entries) per read of a folder.
- **Complexity after:** The longest download, with a limit of four at once.
- **Impact:** Start time of tasks with many inputs; short stops of the page.
- **Proposed fix:** Use a small pool that still counts the bytes against the memory of the task, and `crypto.subtle.digest` in a secure context.

```js
await Promise.all(batch.map(fetchInput))
```

- **Risk:** Low.
- **Effort:** Small (2 days of work)
- **Validation:** Task with 20 inputs of 1 MiB in a browser.
- **Confidence:** Medium

### SRV-050

**Lookups of the pipeline translator**

- **Severity:** P4 Optional
- **Category:** Translation
- **Location:** `shared/core/src/translation/shell.rs:190-207`, `shared/core/src/translation/files.rs:106-124`
- **Function:** needed, keep
- **State:** Open
- **Pull request:** None

Current code:

```rust
FUNCTIONS.iter().find(...); the cache is emptied when it passes 16 MiB
```

- **Evidence:** Proven by code; needs benchmark (likely no gain). The search is linear for each name, and one large file empties the cache of all.
- **Root cause:** Small tables and a simple cache.
- **Complexity now:** O(names x functions).
- **Complexity after:** O(names).
- **Impact:** The work is already limited by budgets and runs outside the runtime threads.
- **Proposed fix:** Use a sorted table, and remove the oldest entries only.

```rust
FUNCTIONS.binary_search_by_key(&name, |f| f.name)
```

- **Risk:** Low.
- **Effort:** Small (hours of work)
- **Validation:** Profile first; do it only if it shows.
- **Confidence:** High

## Client side

### CLI-001

**The command-line agent leaves its work folder and commands behind on Ctrl-C or SIGTERM**

- **Severity:** P1 High
- **Category:** Disk I/O
- **Location:** client/agent/src/lib.rs:223-228 (`run`), client/agent/src/shell.rs:269-273 (process group)
- **State:** Open
- **Pull request:** None
- **Merged id:** INF-009

Current code:

```rust
for worker in workers { let _ = worker.join(); }
let _ = leaving.join();
let _ = fs::remove_dir_all(&agent.work_dir);
```

- **Evidence:** Proven by code: no signal handler exists in client, shared or packaging (the server has one, for SIGTERM only), and this cleanup is the only one. Measured: 133 `synapse-agent-*` folders holding 1,686,652 KB in the temporary folder of one development machine; the count includes folders of test runs, so it is not all from the command-line agent.
- **Root cause:** The process ends by the default action of the signal, so nothing after the join runs. Commands run in their own process group and do not receive the signal of the terminal.
- **Complexity now:** Time O(1) at exit; disk O(restarts x (project cache + open task folders)), with the project cache up to 2 GiB each
- **Complexity after:** Time O(size of the work folder) at exit; disk O(1) folders
- **Impact:** Disk use grows with each restart. The server learns of the exit only when the lease and grace (30 s + 30 s) end, so tasks wait. Commands and containers can go on after the agent ended.
- **From INF-009:** Location: client/agent/src and client/cli/src (no signal handler); docs/scheduling-and-reliability.md:213. No `ctrl_c`, `SIGTERM` or `SIGINT` handling is present in the CLI or agent. Only an embedding app calls the leave path. The documented systemd unit uses `Restart=always`. An agent restart or upgrade leaves its tasks leased for about 60 s, then they run again; commands may run twice. Proposed there: On the first signal stop taking work, stop or finish running tasks and call leave; exit on the second.

Proposed fix:

Handle the signals, stop as the desktop does, and sweep old folders at start.

```rust
let control = config.control.clone();
ctrlc::set_handler(move || control.stop())?;   // feature "termination" for SIGTERM
sweep(&parent, |pid| !alive(pid));             // synapse-agent-<pid>-<n> of dead processes
```

A second signal should end the process at once.

- **Risk:** Medium: a process id can be used again, so the sweep must also check the age or a lock file.
- **Effort:** Medium
- **Validation:** End-to-end test: start a long command, send SIGTERM, then check that the folder is gone, the child ended, and the server gave the task back before the lease ended.
- **Confidence:** High (proven by code); the size per machine needs field data

### CLI-002

**Files made by a container can stay on disk, and nobody is told**

- **Severity:** P1 High
- **Category:** Disk I/O
- **Location:** client/agent/src/shell.rs:151-184 (`docker`), client/agent/src/lib.rs:392 (`execute`), client/agent/src/cache.rs:91-107 (`trim`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
let _ = fs::remove_dir_all(&dir);            // lib.rs
if self.discard(folder, number) { total -= size; }
let _ = fs::remove_dir_all(self.dir.join(TRASH)); // cache.rs
```

- **Evidence:** Proven by code: `docker run` receives no `--user`, both deletions ignore the error, and the cache counts a folder as deleted after the rename to the trash. Not reproduced: the effect needs Linux with rootful Docker and an agent that is not root.
- **Root cause:** Files that the container makes belong to its user, usually root. The agent cannot delete them inside folders that root owns.
- **Complexity now:** Disk O(tasks run in containers), without limit in the failing case; the cache limit does not see the trash
- **Complexity after:** Disk O(running tasks + cache limit)
- **Impact:** A Linux machine that runs container tasks can lose disk to old task folders and to a trash that is outside the 20 GiB limit.

Proposed fix:

Report the failure, count the trash, and delete with the rights that made the files.

```rust
if let Err(error) = fs::remove_dir_all(&dir) {
    docker_remove(&dir).with_context(|| format!("{} stays on disk: {error}", dir.display()))?;
}
```

`--user uid:gid` is the other way, but some images need root.

- **Risk:** Medium: `--user` can break images; the cleanup container is safer but adds one container start in the failing case only.
- **Effort:** Medium
- **Validation:** On Linux with rootful Docker, run `touch` and `mkdir -p a/b && touch a/b/c` in a container task as a normal user, then list the work folder.
- **Confidence:** Medium: code is certain, the effect needs a reproduction

### CLI-003

**The log of a command has no limit and is read whole into memory, twice**

- **Severity:** P1 High
- **Category:** Memory
- **Location:** client/agent/src/shell.rs:53 (log file), client/agent/src/lib.rs:486-490 (`run_command`), client/agent/src/server.rs:161-166 (`put_output`)
- **State:** Partly addressed
- **Pull request:** #284 (merged) removed one other copy per send; #304 (open) compresses the body. The log still has no limit

Current code:

```rust
fs::read(&log).map_err(Into::into)
    .and_then(|bytes| insist(|| self.server.put_output(task_id, &attempt, shell::LOG_NAME, &bytes)))
// put_output: bytes.to_vec()
```

- **Evidence:** Proven by code: no size check between the file and the read, and `to_vec` makes a second copy for each try. The server refuses a file above `max_upload_bytes` (64 MiB by default).
- **Root cause:** The full output is a normal upload, with no cap and no stream.
- **Complexity now:** Memory O(2 x log size) per slot; disk O(log size)
- **Complexity after:** Memory O(part size), 256 KiB on the stream; disk O(cap)
- **Impact:** A command that prints much can use the memory and disk of the machine. Above the server limit a command that succeeded is reported as failed (`upload failed`) after all its work.

Proposed fix:

Cap the log with head and tail, and send it from the file.

```rust
let log = CappedLog::create(&path, HEAD_BYTES, TAIL_BYTES)?;  // writes "... N bytes left out ..."
server.put_output_from(task_id, &attempt, LOG_NAME, File::open(&path)?)?;
```

A log above the limit should give a note, not a failed task.

- **Risk:** Low: users who need the full log should write a file and ask for it as an artifact.
- **Effort:** Medium
- **Validation:** Run a task that prints 100 MiB; check the peak memory, the task state and the note in the log.
- **Confidence:** High (proven by code)

### CLI-004

**The Python SDK downloads the whole job on each poll, and each finished task makes it poll faster**

- **Severity:** P1 High
- **Category:** Network
- **Location:** sdk/python/synapse/futures.py:198-243 (`refresh`, `completed`)
- **State:** Partly addressed
- **Pull request:** #306 (open) adds the compact answer to the server, but the SDK does not use it; #307 (merged) keeps connections open

Current code:

```python
tasks = {task["task_id"]: task for task in cluster.tasks.job(job_id)["tasks"]}
...
if ready:
    delay = FIRST_POLL   # 0.05 s
```

- **Evidence:** Proven by code. Calculated from representative task records: 26,201 bytes per poll at 100 tasks, 262,901 at 1,000 and 526,901 at 2,000.
- **Root cause:** The job endpoint returns every task, and the delay goes back to 50 ms while tasks keep finishing, which is the busiest time of the cluster.
- **Complexity now:** O(N) bytes and JSON work per poll; up to O(N^2) for a job of N tasks
- **Complexity after:** O(changed tasks) per poll; O(N) for the job
- **Impact:** Large maps use most requests, bandwidth and server work to read what did not change. One client can send up to about 20 polls each second less the round trip.

Proposed fix:

Ask for a small answer and keep the delay.

```python
summary = cluster.tasks.job(job_id, compact=True)
if summary["done"] + summary["failed"] != seen:
    tasks = cluster.tasks.job(job_id)["tasks"]
delay = min(delay * 2, poll_interval)      # do not go back to FIRST_POLL
```

The complete fix is an answer with only the tasks changed since a cursor, with a long poll.

- **Risk:** Low for the compact form; retried tasks must still be seen.
- **Effort:** Small, or Medium with a cursor
- **Validation:** Count requests and bytes in the fake server of the SDK tests for maps of 100, 1,000 and 2,000 tasks.
- **Confidence:** High for the code; the total for a real job needs a benchmark

### CLI-005

**Each command task builds two more HTTP clients**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** client/agent/src/lib.rs:665-690 (`heartbeat`, `follow`), client/agent/src/server.rs:30-53 (`copy`, `beside`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
pub fn beside(&self) -> Result<Self> {
    Ok(Self { http: copy(&self.http)?, way: self.way.clone() })
}
```

- **Evidence:** Proven by code: `beside` runs once for the heartbeat of every task and once for the log of every command task. The blocking client of reqwest 0.12 starts one thread with its own runtime, connection pool and TLS setup for each client. The cost was not measured.
- **Root cause:** A separate connection is needed so that a transfer does not hold a heartbeat, but it is made per task and also when gRPC carries the calls.
- **Complexity now:** O(tasks) clients and threads made; O(2 x slots) alive
- **Complexity after:** O(1) clients per agent
- **Impact:** More start time for short tasks, one more TLS handshake each time HTTP is used, and up to 2 more threads per slot.

Proposed fix:

Build the second client once.

```rust
pub struct Server { http: Client, side: Client, way: Arc<Mutex<Way>> }
pub fn beside(&self) -> Self { Self { http: self.side.clone(), side: self.side.clone(), way: self.way.clone() } }
```

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Benchmark 1,000 `true` tasks and count threads and handshakes before and after.
- **Confidence:** High for the code; gain needs a benchmark

### CLI-006

**An idle agent wakes about 121 times per second**

- **Severity:** P2 Medium
- **Category:** CPU
- **Location:** client/runtime/src/lib.rs:19,96-105 (epoch ticker), client/agent/src/lib.rs:294-297 (`leave_at_the_end`), client/agent/src/labels.rs:74-82 (`rest`), client/agent/src/pause.rs
- **State:** Open
- **Pull request:** None

Current code:

```rust
while !stop.load(Ordering::Relaxed) {
    thread::sleep(EPOCH_TICK);   // 10 ms
    engine.increment_epoch();
}
```

- **Evidence:** Proven by code: 100/s (epoch) + 10/s (leave) + 10/s (labels) + 1/s (pause). Measured on a debug build of an earlier version, idle for about 47 h: 462.7 s of processor time (about 0.27% of one core), 16 threads, about 4.5 MB resident, about 18 idle wake-ups per second as the system counts them (it groups timers).
- **Root cause:** State changes are found by sleeping and looking, and the epoch thread runs with no WebAssembly task.
- **Complexity now:** O(time) wake-ups, idle or not
- **Complexity after:** O(events); the ticker costs only while a WebAssembly task runs
- **Impact:** Keeps laptops and phones from deep sleep. The processor time is small.

Proposed fix:

Wait on a condition in the signal, and start the ticker with the first task.

```rust
impl Signal {
    pub fn wait_stopped(&self) { /* Condvar::wait_while(|state| !state.stopped) */ }
    pub fn rest(&self, time: Duration) -> bool { /* Condvar::wait_timeout_while */ }
}
```

- **Risk:** Low: the ticker must run before the first instruction of a task, or its time limit does not work.
- **Effort:** Medium
- **Validation:** Compare idle wake-ups (`powermetrics`, `perf stat -e context-switches`) for 10 minutes on release builds.
- **Confidence:** High for the code; effect on battery needs a benchmark

### CLI-007

**The agent starts helper programs all day, also when idle**

- **Severity:** P2 Medium
- **Category:** CPU
- **Location:** client/agent/src/usage.rs:78-84, client/agent/src/battery.rs:4 (`pmset`), client/agent/src/labels.rs:13,31 (`docker version`), client/agent/src/tools.rs:16,203-225 (tool scan, `reg`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
let usage = sampler.sample(&self.work_dir, self.control.on_battery()); // each 5 s
labels(given, has_docker())                                             // each 15 s
```

- **Evidence:** Proven by code: 17,280 `pmset` starts per day on macOS, 5,760 `docker version` per day, two `reg` calls each 15 s on Windows, and 13 tools each 600 s. Measured under load (n = 20): `pmset` median 14.2 ms, `docker version` median 29.0 ms (maximum 93.8 ms). One scan of 12 tools took about 3.1 s in sequence, of which `mvn` 1,825 ms.
- **Root cause:** Values that change seldom are read by a new process at a fixed short interval.
- **Complexity now:** O(time / interval) process starts
- **Complexity after:** O(changes), or a few starts per hour
- **Impact:** From the medians, about 4 minutes of elapsed helper time per day for `pmset` and about 3 minutes for `docker version` (calculated).

Proposed fix:

Read the battery each 60 s, and Docker through its socket. Ask a tool again only when its file changed.

```rust
let stamp = fs::metadata(&path)?.modified()?;
if known.get(&path) == Some(&stamp) { return kept; }
```

- **Risk:** Low: a change shows later. Keep the check of Docker before the agent takes a container task.
- **Effort:** Medium
- **Validation:** Count process starts for one hour with `eslogger exec` or `execsnoop`.
- **Confidence:** High (code and measurement); times were taken on a busy machine

### CLI-008

**Registration waits for Docker and for a tool scan in sequence**

- **Severity:** P2 Medium
- **Category:** CPU
- **Location:** client/agent/src/lib.rs:141-157 (`run`), client/agent/src/tools.rs (`scan`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
labels: labels(&config.labels, !config.wasm_only && has_docker()),
tools: if config.wasm_only || ... { Vec::new() } else { scanner.scan() },
```

- **Evidence:** Proven by code: up to 20 s for Docker and up to 15 s for each of 13 tools before `register`. Measured: about 3.1 s for the tools on one busy machine, one run.
- **Root cause:** The first registration message holds all facts, and the scan asks one tool after the other.
- **Complexity now:** O(sum of tool times); worst case 20 + 13 x 15 = 215 s
- **Complexity after:** O(1) before the first registration; scan O(slowest tool)
- **Impact:** A node joins late, most on a slow machine or when Docker hangs.

Proposed fix:

Scan in parallel and register with what is known. Send the rest through the existing label watcher.

```rust
let tools = thread::scope(|scope| {
    let asked: Vec<_> = TOOLS.iter().map(|tool| scope.spawn(|| ask(tool))).collect();
    asked.into_iter().filter_map(|tool| tool.join().ok().flatten()).collect()
});
```

- **Risk:** Low: tasks that need a label wait until it arrives.
- **Effort:** Small
- **Validation:** Time from start to `registered as` with a fake tool that sleeps 10 s.
- **Confidence:** High for the code; gain needs a benchmark

### CLI-009

**The processor limit on Unix reads every process each 200 ms for each command**

- **Severity:** P2 Medium
- **Category:** CPU
- **Location:** client/agent/src/throttle.rs:105-123 (`worked`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
let kind = ProcessRefreshKind::nothing().with_cpu();
self.system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
```

- **Evidence:** Proven by code. The refresh kind of sysinfo 0.37 also reads the threads of each process on Linux by default (`tasks: true`). The machine used for this audit had 686 processes.
- **Root cause:** The members of the group are found by a scan of the system, and each command has its own scanner.
- **Complexity now:** O(C x (P + T)) per 200 ms for C paced commands, P processes and T threads
- **Complexity after:** O(P) per 200 ms with one shared scan; O(1) with a cgroup
- **Impact:** The part that limits processor use takes processor time itself, more with more commands. It matters only when a node sets a pace.

Proposed fix:

Share one sample between commands and leave threads out. On Linux use `cpu.max` of cgroup v2 where the agent may write it.

```rust
let kind = ProcessRefreshKind::nothing().with_cpu().without_tasks();
```

- **Risk:** Low for `without_tasks` (check that the process total holds all threads); Medium for cgroups.
- **Effort:** Small, then Medium
- **Validation:** Processor time of the agent with 1, 4 and 8 paced commands on Linux.
- **Confidence:** High for the code; cost needs a benchmark

### CLI-010

**Transfers hold and copy whole files**

- **Severity:** P2 Medium
- **Category:** Memory
- **Location:** shared/protocol/src/lib.rs:754,828,900,922, client/agent/src/server.rs:161-166, shared/link/src/client.rs:112-120 (`collect`), client/agent/src/lib.rs:505-513
- **State:** Partly addressed
- **Pull request:** #284 (merged) removed one copy; #303 (open) lowers the risk, not the cost

Current code:

```rust
Ok(self.transfer(...)?.bytes()?.to_vec())          // protocol
let mut bytes = Vec::new();                         // link: grows part by part
|link| link.put_output(task_id, attempt, name, bytes.to_vec())
```

- **Evidence:** Proven by code. `Vec::from(Bytes)` of bytes 1.12 can take the buffer without a copy when it is the only owner. An artifact may be up to 1 GiB.
- **Root cause:** The interfaces use `&[u8]` and `Vec<u8>`, so each layer makes its own copy.
- **Complexity now:** Memory O(2 x file) per slot, plus growth copies on receive
- **Complexity after:** Memory O(file) with `Bytes`; O(part) with streams
- **Impact:** Peak memory of up to about twice the largest file, times the number of slots.

Proposed fix:

First use `Bytes`, whose clone is O(1). Then stream from and to files.

```rust
pub fn put_output(&self, task_id: u64, attempt: &Attempt, name: &str, bytes: Bytes) -> Result<()> {
    self.call(|link| link.put_output(task_id, attempt, name, bytes.clone()),
              |http| http.put_output(task_id, Some(attempt), name, bytes.clone()))
}
```

- **Risk:** Medium: a signed body needs its hash before the headers, so an HTTP stream reads the file twice.
- **Effort:** Small for `Bytes`, Large for streams
- **Validation:** Peak resident memory for artifacts of 16, 64 and 256 MiB.
- **Confidence:** High for the code; peak needs a benchmark

### CLI-011

**The agent does not know the upload limit of the server**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** shared/core/src/artifacts/patch.rs:15 (`MAX_ARTIFACT`, 1 GiB), client/agent/src/lib.rs:505-513 (`return_files`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
let sent = artifacts::read(&path).and_then(|bytes| send(&name, &bytes));
```

- **Evidence:** Proven by code: the agent allows 1 GiB for an artifact, the server accepts 64 MiB by default. gRPC refuses from the size in the first frame; over HTTP the agent reads and hashes the file and starts to send it.
- **Root cause:** The limit is in `GET /v1/info` but the agent never reads it.
- **Complexity now:** O(file) disk, hash and network for a refused file
- **Complexity after:** O(1): one size check
- **Impact:** A task fails late, after a transfer that could not work.

Proposed fix:

Send the limit in the answer to `register` and check the size before the read.

```rust
ensure!(fs::metadata(&path)?.len() <= limit, "{name} is larger than the {limit} bytes the server accepts");
```

- **Risk:** Low: old servers send no limit, so keep it optional.
- **Effort:** Small
- **Validation:** Return a 65 MiB artifact over HTTP and count the bytes sent.
- **Confidence:** High (proven by code)

### CLI-012

**Files go one at a time, each with its own round trips**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** client/agent/src/lib.rs:516-531,643-660, client/cli/src/main.rs:927-953,993-999, sdk/python/synapse/cluster.py:111, sdk/python/synapse/tasks.py:25-43
- **State:** Partly addressed
- **Pull request:** #307 (merged) removes connection setup in the SDK, not the sequence

Current code:

```rust
for (path, name) in chunk.iter().zip(&names) {
    client.put_input(task.task_id, name, fs::read(path)?)?;
}
client.ready(task.task_id)?;
```

- **Evidence:** Proven by code. Calculated: 1,000 files in batches of 4 are 250 creates, 1,000 uploads and 250 `ready` calls, 1,500 requests in sequence.
- **Root cause:** One loop, one request, one wait.
- **Complexity now:** O(n x RTT + bytes / bandwidth)
- **Complexity after:** O(n x RTT / c + bytes / bandwidth) with c transfers at once
- **Impact:** On a link with latency most of the time of many small files is waiting. At 50 ms per round trip, 1,500 requests wait 75 s (calculated).

Proposed fix:

Use a small fixed number of transfers at once, or the existing batch frames.

```rust
thread::scope(|scope| for part in chunks.chunks(chunks.len().div_ceil(4)) { scope.spawn(|| submit(part)); });
```

- **Risk:** Medium: keep c small (4), or the upload limit of the server answers 503.
- **Effort:** Medium
- **Validation:** Submit 1,000 files of 10 KB with 50 ms of added latency, c = 1, 4, 8.
- **Confidence:** High for the code; gain needs a benchmark

### CLI-013

**Retries have no jitter, and every slot retries alone**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** client/agent/src/lib.rs:51,101 (`insist`), client/agent/src/lib.rs:264-285 (`register`), client/agent/src/lib.rs:361-362 (poll), shared/protocol/src/lib.rs:667-683 (`send`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
self.control.fail(format!("poll failed: {error:#}"));
thread::sleep(Duration::from_secs(3));
```

- **Evidence:** Proven by code: fixed 3 s for polls and results, 1 to 15 s doubled for registration, 1 to 5 s linear for 503.
- **Root cause:** Fixed delays keep clients that failed together in step.
- **Complexity now:** After an outage: nodes x slots requests within one round trip, each 3 s
- **Complexity after:** The same work spread over the delay; one probe per agent
- **Impact:** A server that restarts gets every slot of every node at the same time and can answer 503 again. 100 nodes of 12 slots are 1,200 polls per 3 s (calculated). Each slot also writes one log line each time.

Proposed fix:

Full jitter, a higher cap, and one shared state per agent.

```rust
let cap = base.saturating_mul(1 << tries.min(5)).min(Duration::from_secs(60));
thread::sleep(cap.mul_f64(rand::random::<f64>()));
```

- **Risk:** Low: some agents come back later, by at most the cap.
- **Effort:** Small
- **Validation:** Simulate 100 agents, restart the server, and plot requests per 100 ms.
- **Confidence:** High for the code; server effect needs a load test

### CLI-014

**A heartbeat in trouble can last longer than the lease**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** client/agent/src/heartbeat.rs, shared/protocol/src/lib.rs:667-683 (`send`), shared/link/src/client.rs (call time limits)
- **State:** Open
- **Pull request:** None

Current code:

```rust
for attempt in 1..=BUSY_RETRIES {
    let response = self.attempt(copy)?;
    ...
    thread::sleep(Duration::from_secs(attempt));   // 1 + 2 + 3 + 4 + 5
}
```

- **Evidence:** Proven by code. Calculated worst case after the 10 s interval: gRPC 20 s, then HTTP with 6 tries of up to 10 s and 15 s of sleep. This is more than lease plus grace (60 s).
- **Root cause:** Each layer has its own limit, and none knows the time left in the lease.
- **Complexity now:** Worst case above 100 s per beat
- **Complexity after:** At most one interval per beat
- **Impact:** The server can give a healthy task to another node while the first still works, so the work runs twice.

Proposed fix:

Give the beat one deadline and no inner retry; the next beat is the retry.

```rust
server.heartbeat_before(Instant::now() + Duration::from_secs(HEARTBEAT_SECS), task_id, &agent_id, attempt_id)
```

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Fake server that answers 503 slowly; check that a beat never lasts more than 10 s.
- **Confidence:** High for the arithmetic; how often it happens is not known

### CLI-015

**Transfers and heartbeats share one gRPC connection**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** shared/link/src/client.rs:55-84 (`Link::new`), client/agent/src/server.rs:47-53 (`beside`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
service: AgentClient::new(endpoint.connect_lazy())   // one channel
way: self.way.clone()                                 // beside() keeps the same channel
```

- **Evidence:** Proven by code that the connection is shared, although the comment on `beside` promises another one. A delay was not measured.
- **Root cause:** `beside` copies the HTTP client only.
- **Complexity now:** Beat latency O(bytes queued / uplink)
- **Complexity after:** Beat latency O(RTT)
- **Impact:** On a slow uplink, a large upload can hold heartbeats, work polls and logs in the same socket queue. All of them also stop together when the connection breaks.

Proposed fix:

Use a second channel for `Read` and `Write`.

```rust
Self { control: AgentClient::new(endpoint.clone().connect_lazy()), bulk: AgentClient::new(endpoint.connect_lazy()), .. }
```

- **Risk:** Low: one more connection per agent on the server, only while files move.
- **Effort:** Small
- **Validation:** Limit the uplink to 1 Mbit/s, upload 64 MiB, and record the latency of beats.
- **Confidence:** Medium: needs a benchmark

### CLI-016

**Every task reads, hashes and writes the whole project again**

- **Severity:** P2 Medium
- **Category:** Disk I/O
- **Location:** client/agent/src/project.rs:84-123 (`prepare`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
for file in &project.files {
    let bytes = self.read(server, sha, file)?;   // read and hash
    fs::write(&path, bytes)?;
}
self.trim();
```

- **Evidence:** Proven by code: a cached file is read, hashed and written for every task; a new file is hashed twice and written twice. The trim lists the whole cache folder after each task.
- **Root cause:** The folder of the task is built from bytes in memory, and the cache is not trusted between tasks.
- **Complexity now:** O(project bytes) read, hashed and written per task, plus O(F log F) for the trim
- **Complexity after:** O(files) clone calls on file systems with copy-on-write; O(bytes) kernel copy elsewhere
- **Impact:** Test shards of one project repeat the same disk work on each machine.

Proposed fix:

Copy in the kernel, and check a cached file once per agent run.

```rust
if self.checked(&file.sha) { fs::copy(self.dir.join(&file.sha), &path)?; } else { self.verify_then_copy(file, &path)?; }
```

`fs::copy` clones on APFS and can use `copy_file_range` on Linux. Trim after a store, or once per hour.

- **Risk:** Medium: never use hard links, because a command could change the cache.
- **Effort:** Medium
- **Validation:** Time `prepare` for 100 and 5,000 files, cold and warm.
- **Confidence:** High for the code; gain needs a benchmark

### CLI-017

**The project cache is deleted at each restart**

- **Severity:** P2 Medium
- **Category:** Cache
- **Location:** client/agent/src/lib.rs:189,227
- **State:** Open
- **Pull request:** None

Current code:

```rust
projects: Projects::new(work_dir.join("files")),
...
let _ = fs::remove_dir_all(&agent.work_dir);
```

- **Evidence:** Proven by code: the cache is in a folder named with the process id, which is deleted at the end or left behind (CLI-001).
- **Root cause:** The cache was put in the folder of the run, not in the folder of the user.
- **Complexity now:** O(project bytes) download after each restart
- **Complexity after:** O(changed files)
- **Impact:** Each update, reboot or pause of the desktop agent downloads projects again.

Proposed fix:

Put it beside the dependency cache, which already has private rights.

```rust
projects: Projects::new(cache_dir.join("files")),
```

- **Risk:** Low: two agents of one user would share it, so store with a rename, and check the hash on read.
- **Effort:** Small
- **Validation:** Restart the agent between two tasks of one project and count bytes read.
- **Confidence:** High (proven by code)

### CLI-018

**Dependency caches have a limit per cluster, but no check of free disk**

- **Severity:** P2 Medium
- **Category:** Cache
- **Location:** client/agent/src/cache.rs:14,93-131 (`trim`, `size`), client/agent/src/lib.rs:171
- **State:** Partly addressed
- **Pull request:** #301 (merged) shortens the path only; issue #308 asks for a disk requirement

Current code:

```rust
let folders: Vec<_> = self.folders().into_iter().map(|(_, folder)| (size(&folder), folder)).collect();
```

- **Evidence:** Proven by code: 20 GiB for each cluster id, no code deletes the folder of a cluster the machine left, and nothing reads the free space. The first task with a cache after a start, and then one each hour, walks every file.
- **Root cause:** The size is not stored, and the limit belongs to one cluster only.
- **Complexity now:** Disk O(20 GiB x clusters ever joined); O(all cached files) metadata reads per trim
- **Complexity after:** Disk O(one limit for the machine); O(caches) per trim
- **Impact:** Can fill the disk of a user machine. `node_modules` and Cargo folders have many small files, so the walk is long, and it is in the way of a task.

Proposed fix:

One limit for the parent folder, less when the disk is short, with sizes saved when a cache is released.

```rust
let limit = CACHE_LIMIT.min(free_space(&root)? / 4);
```

- **Risk:** Low: more cache misses on small disks.
- **Effort:** Medium
- **Validation:** Time the trim with 200,000 files; join two clusters and check the total.
- **Confidence:** High for the code; walk time needs a benchmark

### CLI-019

**The desktop gateway takes the session lock on async threads while slow work holds it**

- **Severity:** P2 Medium
- **Category:** CPU
- **Location:** client/desktop/src/gateway.rs:137-150 (`change`), 197-204 (`config`, `forward`)
- **State:** Open
- **Pull request:** None
- **Merged id:** INF-020

Current code:

```rust
let mut session = lock(&app.session);
act(&mut session).map(|()| session.state())     // join, sign in, stop
...
async fn forward(..) { let upstream = lock(&app.session).upstream();
```

- **Evidence:** Proven by code: `change` holds a `std::sync::Mutex` through network and stop work of up to 10 s, and `forward` waits for the same lock in an async function.
- **Root cause:** One lock protects both the slow change and a value that each request reads.
- **Complexity now:** Request wait O(time of the change)
- **Complexity after:** O(1)
- **Impact:** The window stops while the user signs in, joins or leaves. Blocked runtime threads hold unrelated requests too.
- **From INF-020:** Location: client/desktop/src/gateway.rs:137-143,198,204; client/desktop/src/session.rs:195-214,287-299. `change` holds a `std::sync::Mutex` in a blocking task while `sign_in` does HTTP calls and `close` waits for commands (up to 10 s) or joins the server thread. `config` and `forward` take the same mutex directly in async handlers. While signing in, starting or leaving, every `/v1` call of the window blocks a runtime worker; the screens can freeze. Proposed there: Keep upstream and addresses in a separate short-lived lock or watch channel; do network and joins outside the session lock.

Proposed fix:

Publish the address in its own cell.

```rust
upstream: Arc<RwLock<Option<String>>>,   // written at the end of each change
let upstream = app.upstream.read().unwrap_or_else(PoisonError::into_inner).clone();
```

- **Risk:** Low: a request during a change uses the old address.
- **Effort:** Small
- **Validation:** Join an address that does not answer and time `GET /` through the gateway.
- **Confidence:** High (proven by code)

### CLI-020

**The desktop gateway has no time limits for the server**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** client/desktop/src/gateway.rs:80 (`Gateway::new`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()?
```

- **Evidence:** Proven by code: reqwest sets no connect, read or total limit by default.
- **Root cause:** The client was built without limits.
- **Complexity now:** A request can wait until the system gives up
- **Complexity after:** At most 10 s to connect and 60 s without data
- **Impact:** When the server is away the dashboard waits with no error, and open requests stay in memory.

Proposed fix:

```rust
.connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(60))
```

- **Risk:** Low: use a read limit, not a total one, so that large downloads still work.
- **Effort:** Small
- **Validation:** Point the gateway to an address that drops packets.
- **Confidence:** High (proven by code)

### CLI-021

**The CLI polls at a fixed 500 ms and stops at the first error**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** client/cli/src/main.rs:866-874 (`run_command`), 957-970 (`submit`), 701-704 (install), client/cli/src/workflow.rs:113-141 (`follow`)
- **State:** Partly addressed
- **Pull request:** #306 (open) makes the job answer small; the interval and the error handling stay

Current code:

```rust
let info = client.job(&job_id)?;
if settled(&info, 1)? { break info; }
thread::sleep(Duration::from_millis(500));
```

- **Evidence:** Proven by code. Calculated: 2 requests per second for each waiter less the round trip; 100 waiters behind one address reach the limit of 12,000 requests per minute.
- **Root cause:** No backoff, no long poll, and `?` on each answer.
- **Complexity now:** O(time x N) for a job of N tasks
- **Complexity after:** O(log time) then one request per 5 s, or O(changes) with a long poll
- **Impact:** CI systems with many waiters send much traffic. One lost connection ends the wait with an error although the job goes on, so CI runs it again.

Proposed fix:

```rust
let mut delay = Duration::from_millis(200);
loop {
    match client.job_summary(&job_id) {
        Ok(info) if settled(&info, sent)? => break,
        Err(error) if permanent(&error) => return Err(error),
        _ => {}
    }
    thread::sleep(delay);
    delay = (delay * 3 / 2).min(Duration::from_secs(5));
}
```

- **Risk:** Low: the end of a long job shows up to 5 s later without a long poll.
- **Effort:** Small
- **Validation:** Stop the server for 5 s during a wait; count requests for a job of 10 minutes.
- **Confidence:** High (proven by code)

### CLI-022

**The SDK sends the module again for every submit**

- **Severity:** P2 Medium
- **Category:** Cache
- **Location:** sdk/python/synapse/cluster.py:213-232 (`_require`, `_upload`)
- **State:** Partly addressed
- **Pull request:** #307 (merged) makes each upload cheaper, not less frequent; #304 (open)

Current code:

```python
response = self._transport.request("PUT", "/v1/modules", data, "application/octet-stream")
```

- **Evidence:** Proven by code: one submit with I inputs makes up to 6 + I requests: nodes, info, module, existing job, create, inputs, ready.
- **Root cause:** The client does not remember what it sent or what it asked a moment ago.
- **Complexity now:** O(calls x module bytes)
- **Complexity after:** O(module bytes) once per cluster object
- **Impact:** A loop of `submit` uploads the same module each time. `map` does it once.

Proposed fix:

```python
sha = hashlib.sha256(data).hexdigest()
if sha not in self._modules:
    self._transport.request("PUT", "/v1/modules", data, "application/octet-stream")
    self._modules.add(sha)
```

Forget the hash and send once more when the server does not know the module. Keep `info()` for the life of the object.

- **Risk:** Low: the server can delete an unused module, so the second try is necessary.
- **Effort:** Small
- **Validation:** Count requests and bytes for 100 submits of a 1 MB module.
- **Confidence:** High (proven by code)

### CLI-023

**The SDK keeps the outputs of up to 1,024 results, and all inputs while a map runs**

- **Severity:** P2 Medium
- **Category:** Memory
- **Location:** sdk/python/synapse/cluster.py:103,263-271, sdk/python/synapse/futures.py:61
- **State:** Open
- **Pull request:** None

Current code:

```python
tasks = [read_inputs(item) for item in inputs]
...
if len(self._sent) > REMEMBERED: self._sent.popitem(last=False)
```

- **Evidence:** Proven by code: the limit counts futures, not bytes. A future keeps its input files until the task succeeds, also with `retries=0` when they can never be sent again, and `map` reads all inputs before the first upload.
- **Root cause:** Repeated pure calls are answered from the stored future, which owns all its data.
- **Complexity now:** O(1,024 x outputs) kept; O(all inputs) in `map` until the tasks end
- **Complexity after:** O(byte limit) kept; O(inputs being sent) in `map`
- **Impact:** 1,024 results of 10 MB would be about 10 GB (calculated). Notebooks and services live long, so the memory is not given back.

Proposed fix:

Limit by bytes, drop inputs when no retry is left, and read inputs when they are sent.

```python
while self._kept_bytes > KEEP_BYTES:
    _, old = self._sent.popitem(last=False)
    self._kept_bytes -= old.size
```

- **Risk:** Low: an old call is asked from the server again. The check of input sizes must use file sizes.
- **Effort:** Medium
- **Validation:** `tracemalloc` for a map of 1,000 inputs of 1 MB.
- **Confidence:** High (proven by code)

### CLI-024

**The SDK opens a connection for each request, and task creation cannot be repeated safely**

- **Severity:** P2 Medium
- **Category:** Network
- **Location:** sdk/python/synapse/transport.py, sdk/python/synapse/tasks.py:25-43
- **State:** Partly addressed
- **Pull request:** #307 (merged) fixes the connections; #317 (open) restores the retry for 503. The request key is open

Current code:

```python
with self._opener.open(request, timeout=self.timeout) as response:   # transport.py
    return response.read()
task = self.transport.json("POST", "/v1/tasks", spec.payload(job_id, files))   # tasks.py
```

- **Evidence:** Proven by code. The time of a handshake was not measured.
- **Root cause:** `urllib` keeps no connections, and the create call sends no key that lets the server see a repeat.
- **Complexity now:** O(requests) handshakes
- **Complexity after:** O(1) handshakes per thread
- **Impact:** Polls and many small inputs pay for TCP and TLS each time. After a lost answer the client cannot know if the task exists.

Proposed fix:

Take #307, keep the retry for 503, and send a key.

```python
body["request_key"] = uuid.uuid4().hex   # the same value on each try
```

- **Risk:** Medium: #307 as read removes the old retry (6 tries with a growing delay) for 503, which the server uses for "try again". It should come back before the merge.
- **Effort:** Small
- **Validation:** Fake server that answers 503 twice, then 200; and one that closes a kept connection.
- **Confidence:** High (proven by code)

### CLI-025

**Slots compile the same module at the same time**

- **Severity:** P2 Medium
- **Category:** CPU
- **Location:** client/agent/src/lib.rs:369-380 (`module`), client/runtime/src/lib.rs:150-153
- **State:** Fixed after the snapshot
- **Pull request:** #283 (merged): one compile per module, checked on the default branch

Current code:

```rust
if let Some(module) = self.modules.get(sha) { return Ok(module); }
let bytes = self.server.get_module(sha)?;
let module = self.runtime.compile(&bytes)?;
```

- **Evidence:** Proven by code: nothing between the miss and `keep` stops a second slot. Each run also makes a linker and a small runtime.
- **Root cause:** The cache has no single flight.
- **Complexity now:** O(slots) downloads and compiles for the first tasks of a job
- **Complexity after:** O(1)
- **Impact:** The start of each job wastes processor time on all cores. The compiler also uses many threads, so the slots compete.

Proposed fix:

```rust
let cell = self.cells.lock().entry(sha.into()).or_default().clone();   // Arc<OnceLock<Module>>
```

An error must not stay in the cell.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Start 12 tasks of one new module and count the compiles.
- **Confidence:** High (proven by code)

### CLI-026

**Slots take tasks without a look at free memory**

- **Severity:** P2 Medium
- **Category:** Memory
- **Location:** client/agent/src/lib.rs:300-370 (`work`), client/agent/src/lib.rs (`slots`)
- **State:** Partly addressed
- **Pull request:** #303 (open), issue #295

Current code:

```rust
let slots = slots(config.concurrency, cpus);   // one per core
```

- **Evidence:** Proven by code. Described in issue #295.
- **Root cause:** The number of slots follows the cores, not the memory in use by the user.
- **Complexity now:** Memory O(slots x task memory)
- **Complexity after:** Memory O(free memory)
- **Impact:** The machine can start to swap when its user also works on it.

Proposed fix:

Merge #303, and share its sample: it makes a new `System` per slot and looks each second.

```rust
static MEMORY: Mutex<Option<(Instant, u64)>>   // one reading per second for all slots
```

- **Risk:** Low.
- **Effort:** Small
- **Validation:** 12 slots with 1 GiB tasks on a machine with 8 GiB free.
- **Confidence:** High

### CLI-027

**Usage reports go out each 5 s even when nothing changes**

- **Severity:** P3 Low
- **Category:** Network
- **Location:** client/agent/src/usage.rs:74-105 (`report_usage`)
- **State:** Open
- **Pull request:** None. #302 (open) changes the disk part of a sample

Current code:

```rust
match self.server.http().report_usage(&self.agent_id(), &usage) { ... }
```

- **Evidence:** Proven by code: one signed request each 5 s, 17,280 per node per day.
- **Root cause:** A fixed interval, not a report on change.
- **Complexity now:** O(time) requests per node
- **Complexity after:** O(changes), with a slow keep-alive
- **Impact:** 1,000 idle nodes send 200 requests per second (calculated). It also keeps the radio of a phone on.

Proposed fix:

```rust
if idle && usage.close_to(&last) && sent.elapsed() < Duration::from_secs(30) { continue; }
```

- **Risk:** Low: the dashboard keeps 60 samples per node, so charts get a longer step. New limits and requests to install a tool come in the answer, so they reach an idle node later.
- **Effort:** Small
- **Validation:** Requests per hour of one idle node.
- **Confidence:** High (proven by code)

### CLI-028

**The gRPC channel sends a ping each 10 s when idle**

- **Severity:** P3 Low
- **Category:** Network
- **Location:** shared/link/src/client.rs:23-24,59-64
- **State:** Open
- **Pull request:** None

Current code:

```rust
.http2_keep_alive_interval(PING)   // 10 s
.keep_alive_while_idle(true)
```

- **Evidence:** Proven by code: 8,640 pings per day per node. The effect on a battery was not measured.
- **Root cause:** One short interval for all devices.
- **Complexity now:** O(time / 10 s)
- **Complexity after:** O(time / 30 s) or longer on battery
- **Impact:** More radio use on phones and laptops.

Proposed fix:

```rust
let ping = if on_battery { 45 } else { 15 };
```

- **Risk:** Medium: some proxies close quiet connections after 60 s, and a dead link is seen later.
- **Effort:** Small
- **Validation:** Battery use of a phone for 1 h with 10 s and 45 s.
- **Confidence:** Medium: needs a benchmark

### CLI-029

**Live logs of all commands wait for each other, and the full log is sent again at the end**

- **Severity:** P3 Low
- **Category:** Network
- **Location:** shared/link/src/client.rs:295-320 (`append_log`), client/agent/src/follow.rs, client/agent/src/lib.rs:486-490
- **State:** Open
- **Pull request:** None

Current code:

```rust
let mut current = self.logs.lock().await;
...
let answer = logs.send(&part).await?;
```

- **Evidence:** Proven by code: one stream, one part and one answer at a time for all slots. The end of a task joins the thread that follows the log.
- **Root cause:** The stream is used as a request and an answer, under a lock.
- **Complexity now:** O(slots x RTT) per round of parts; 2 x log bytes in the worst case
- **Complexity after:** O(RTT) per round
- **Impact:** With a long round trip, live logs get late, and the end of a task can wait up to the report limit (10 s).

Proposed fix:

Let several parts be on the way, and match each answer by task and offset. Keep the final upload, which is the complete copy.

- **Risk:** Medium: the order inside one task must stay.
- **Effort:** Medium
- **Validation:** 12 noisy commands with 200 ms of latency; measure the age of the log.
- **Confidence:** High for the code; delay needs a benchmark

### CLI-030

**The output of a container is written to disk twice**

- **Severity:** P3 Low
- **Category:** Disk I/O
- **Location:** client/agent/src/shell.rs:151-184 (`docker`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
.args(["run", "--rm", "--name", &script.container, "-w", "/work", "-v"])
```

- **Evidence:** Proven by code: no `--log-driver`, so Docker keeps its default log next to `output.log`.
- **Root cause:** The default log driver of Docker stays on.
- **Complexity now:** Disk O(2 x output), with JSON on top
- **Complexity after:** Disk O(output)
- **Impact:** More disk writes for noisy builds.

Proposed fix:

```rust
.args(["run", "--rm", "--log-driver", "none", ...])
```

- **Risk:** Low: `docker logs` stops to work for these containers; the attached output still comes.
- **Effort:** Small
- **Validation:** Print 100 MiB in a container and look at the log file of Docker.
- **Confidence:** Medium: the default driver depends on the machine

### CLI-031

**The module cache counts modules, not bytes, and nothing is kept on disk**

- **Severity:** P3 Low
- **Category:** Cache
- **Location:** client/agent/src/modules.rs:14-45, client/runtime/src/lib.rs:80-95
- **State:** Partly addressed
- **Pull request:** #283 (merged) adds a single flight; the limit is still 16 modules of any size

Current code:

```rust
if kept.len() >= KEPT { kept.remove(0); }   // 16
```

- **Evidence:** Proven by code: 16 compiled modules of any size, lost at restart. Wasmtime has a compile cache on disk that is not turned on.
- **Root cause:** A simple limit for small modules.
- **Complexity now:** Memory O(16 x largest module); compile O(module) after each restart
- **Complexity after:** Memory O(byte limit); O(load) after a restart
- **Impact:** Large modules can use much memory; each restart compiles again.

Proposed fix:

Limit by the size of the compiled image, and set `Config::cache` with a private folder.

- **Risk:** Medium: the cache folder holds machine code, so only the user may write it.
- **Effort:** Medium
- **Validation:** Compile time and resident size for modules of 1, 10 and 50 MB.
- **Confidence:** High for the code; gain needs a benchmark

### CLI-032

**WebAssembly runs with both fuel and epoch checks**

- **Severity:** P3 Low
- **Category:** CPU
- **Location:** client/runtime/src/lib.rs:83-84
- **State:** Open
- **Pull request:** None

Current code:

```rust
config.consume_fuel(true);
config.epoch_interruption(true);
```

- **Evidence:** Proven by code. The cost was not measured here.
- **Root cause:** Fuel gives the count, epochs give the time limit and the pause.
- **Complexity now:** O(blocks) checks of two kinds
- **Complexity after:** O(blocks) checks of one kind
- **Impact:** May slow tight loops.

Proposed fix:

Measure first. If the gain is clear, count fuel only when the task sets a limit; the engine setting is per engine, so this needs two engines.

- **Risk:** Medium: `fuel_used` is part of the result, and `validate` compares results.
- **Effort:** Medium
- **Validation:** Run the bench with fuel only, epoch only and both.
- **Confidence:** Low: needs a benchmark

### CLI-033

**Tasks that start together download the same project files**

- **Severity:** P3 Low
- **Category:** Cache
- **Location:** client/agent/src/project.rs:84-105 (`prepare`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
let missing = project.files.iter().filter(|file| ... !self.dir.join(&file.sha).is_file())
```

- **Evidence:** Proven by code: each slot makes its own list of missing files, and there is no lock per project.
- **Root cause:** No single flight.
- **Complexity now:** O(slots x project bytes)
- **Complexity after:** O(project bytes)
- **Impact:** The first shards of a job on a node download everything once per slot.

Proposed fix:

One lock per project hash around the download only.

```rust
let _one = self.loading(sha).lock();   // then compute `missing`
```

- **Risk:** Low: a task that is taken back must leave the wait, so use a wait with a time limit.
- **Effort:** Small
- **Validation:** 12 shards of one new project; count the bytes read.
- **Confidence:** High (proven by code)

### CLI-034

**A slot deletes the task folder before it asks for more work**

- **Severity:** P3 Low
- **Category:** Disk I/O
- **Location:** client/agent/src/lib.rs:392 (`execute`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
let _ = fs::remove_dir_all(&dir);
result
```

- **Evidence:** Proven by code. The time was not measured.
- **Root cause:** The deletion is in line.
- **Complexity now:** O(files) between two tasks
- **Complexity after:** O(1): rename, then delete in another thread
- **Impact:** After a build with many files the slot is idle while it deletes.

Proposed fix:

Rename to a trash folder and delete in one thread. Keep the queue short so that disk use stays limited.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Time to delete a folder with 50,000 files.
- **Confidence:** Medium: needs a benchmark

### CLI-035

**The CLI lists all nodes for a check that the server makes too**

- **Severity:** P3 Low
- **Category:** Network
- **Location:** client/cli/src/main.rs:840-853 (`run_command`), 730-745 (`describe`)
- **State:** Partly addressed
- **Pull request:** #306 (open) adds `history=false` to the server; the CLI does not use it

Current code:

```rust
client.nodes()?.iter().filter(|node| node.shell && ...)
for task in job.tasks { let detail = client.task(task.task_id)?; }
```

- **Evidence:** Proven by code: the full node list comes with up to 60 samples per node, and `describe` makes one request per task.
- **Root cause:** The answers of the API are used as they are.
- **Complexity now:** O(nodes x history); O(tasks) requests
- **Complexity after:** O(1); O(1) requests with events in one answer
- **Impact:** Slow `run` in large clusters, slow `describe` for large jobs.

Proposed fix:

Leave the check to the server, or ask with `history=false`. Add the events of a job to one endpoint.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Size of `/v1/nodes` with 1,000 nodes.
- **Confidence:** High (proven by code)

### CLI-036

**The CLI always uploads the module**

- **Severity:** P3 Low
- **Category:** Cache
- **Location:** client/cli/src/main.rs:923 (`submit`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
let sha = client.put_module(fs::read(&options.module)?)?.sha;
```

- **Evidence:** Proven by code.
- **Root cause:** No question whether the server has it.
- **Complexity now:** O(module) per submit
- **Complexity after:** O(1) when it is known
- **Impact:** Repeated submits of a large module wait for the uplink.

Proposed fix:

Hash the file and ask first with `HEAD /v1/modules/{sha}` (new endpoint).

- **Risk:** Low: the server can delete a module between the question and the task, so upload on 404.
- **Effort:** Small
- **Validation:** Submit the same 20 MB module twice.
- **Confidence:** High (proven by code)

### CLI-037

**The desktop deletes the old work folder before it shows a window**

- **Severity:** P3 Low
- **Category:** Disk I/O
- **Location:** client/desktop/src/session.rs:100 (`open`), client/desktop/src/main.rs:45-47 (`setup`)
- **State:** Open
- **Pull request:** None
- **Merged id:** INF-023

Current code:

```rust
let _ = fs::remove_dir_all(dir.join("work"));
```

- **Evidence:** Proven by code: it runs on the main thread. The time was not measured.
- **Root cause:** Clean-up is part of `open`.
- **Complexity now:** O(files left by the last run) before the window
- **Complexity after:** O(1): one rename
- **Impact:** After a crash with a large project the start looks frozen.
- **From INF-023:** Location: client/desktop/src/session.rs:99-100; client/desktop/src/main.rs (`setup`). `Session::open` calls `remove_dir_all` on `work` synchronously inside `setup`. A large leftover directory delays the window. Proposed there: Rename it and delete on a thread.

Proposed fix:

```rust
fs::rename(&work, &old).ok();
thread::spawn(move || fs::remove_dir_all(old));
```

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Start with 50,000 files in the old folder.
- **Confidence:** High for the code; time needs a benchmark

### CLI-038

**The gateway turns off caching for the assets of the dashboard**

- **Severity:** P3 Low
- **Category:** Cache
- **Location:** client/desktop/src/gateway.rs:132
- **State:** Open
- **Pull request:** None. #304 (open) adds compression
- **Merged id:** INF-021

Current code:

```rust
headers.insert("cache-control", HeaderValue::from_static("no-store"));
```

- **Evidence:** Proven by code: one header set for every answer of the window.
- **Root cause:** One rule for data and for files with a hash in the name.
- **Complexity now:** O(all assets) per load
- **Complexity after:** O(changed assets)
- **Impact:** Each load reads and parses all scripts again. They come from memory, so the cost is small.
- **From INF-021:** Location: client/desktop/src/gateway.rs:125-134. `protect` sets `cache-control: no-store` on every response, including hashed dashboard files, and `asset` returns an owned copy each time. Assets are read again on every full load; small on loopback. Proposed there: Cache hashed asset paths as immutable; keep `no-store` for `/v1`, `/desktop` and HTML.

Proposed fix:

Use `public, max-age=31536000, immutable` for names with a hash, `no-store` for the rest. Declare the gzip feature of reqwest in the desktop package when #304 lands, instead of relying on another package to turn it on.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Load time of the window, second load.
- **Confidence:** High for the code

### CLI-040

**The bench measures one image task, once**

- **Severity:** P3 Low
- **Category:** CPU
- **Location:** client/bench/src/main.rs
- **State:** Open
- **Pull request:** None

Current code:

```rust
fn main()   // one workload, one run, text output
```

- **Evidence:** Proven by code: no warm-up, no repeat, no machine-readable output, and no case for transfers, polls, start time or idle cost.
- **Root cause:** It was made to compare native and sandbox code for one case.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** No finding here can be watched for regressions.

Proposed fix:

Add cases for: empty task, 1,000 small files, large project, idle agent for 10 minutes. Repeat 10 times and print the median and spread as JSON.

- **Risk:** Low.
- **Effort:** Medium
- **Validation:** Two runs on one quiet machine agree within the spread.
- **Confidence:** High (proven by code)

### CLI-041

**`as_completed` downloads every output before it gives the first**

- **Severity:** P3 Low
- **Category:** Memory
- **Location:** sdk/python/synapse/futures.py:198-221 (`refresh`, `completed`)
- **State:** Open
- **Pull request:** None

Current code:

```python
for future in group.values():
    future.update(tasks.get(future.task_id))
```

- **Evidence:** Proven by code: `update` reads the outputs of each finished task, in sequence, before `yield from ready`.
- **Root cause:** The state and the outputs are read in one step.
- **Complexity now:** Time to first result O(ready x output)
- **Complexity after:** O(one output)
- **Impact:** When many tasks end together the caller waits for all downloads.

Proposed fix:

Mark the future as done in `refresh`, and download in `result()` or just before the `yield`.

- **Risk:** Low: errors of a download show at another place.
- **Effort:** Medium
- **Validation:** 100 tasks that ended before the first poll; time to the first result.
- **Confidence:** High (proven by code)

### CLI-042

**Error reports start a thread and an HTTP client in each short CLI command**

- **Severity:** P3 Low
- **Category:** CPU
- **Location:** shared/telemetry/src/lib.rs, shared/telemetry/src/transport.rs
- **State:** Open
- **Pull request:** None

Current code:

```rust
thread::spawn(move || send_all(inbox, &url, &auth));
// send_all builds reqwest::blocking::Client before it reads the first message
```

- **Evidence:** Proven by code: made at the start when a report address is set. The client is built on the worker thread, so it does not stop the command, but a flush at the exit waits until the client is ready. The time was not measured.
- **Root cause:** The transport is ready before there is an event.
- **Complexity now:** O(1) per command, always
- **Complexity after:** O(1) only after the first event
- **Impact:** May add time to `synapse` commands that last some milliseconds.

Proposed fix:

```rust
static CLIENT: OnceLock<Client> = OnceLock::new();   // built by the first envelope
```

- **Risk:** Low: the first event must still be sent before the exit.
- **Effort:** Small
- **Validation:** `hyperfine 'synapse --version'` with and without the address.
- **Confidence:** Medium: needs a benchmark

### CLI-043

**The window asks for the machine state each 2 s, also when it is hidden**

- **Severity:** P3 Low
- **Category:** Network
- **Location:** client/desktop/dashboard.ref (pinned dashboard: `features/desktop/provider.tsx:13,55`), client/desktop/src/gateway.rs (`state`)
- **State:** Open
- **Pull request:** None

Current code:

```ts
const POLL_MS = 2000;
const timer = setInterval(refresh, POLL_MS);
```

- **Evidence:** Proven by code of the pinned dashboard: `setInterval` has no check of `document.hidden`, which the other polls of the dashboard do have. A webview may slow timers of hidden windows by itself.
- **Root cause:** This poll does not use the shared `poll` helper.
- **Complexity now:** O(time) requests, and they can overlap
- **Complexity after:** O(time visible)
- **Impact:** Small idle cost. While a change holds the session lock (CLI-019), the requests queue.

Proposed fix:

Use the shared helper, which waits for the last answer and stops when the window is hidden, or push state from Rust with a Tauri event.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Requests per minute with the window hidden.
- **Confidence:** Medium: only this file of the dashboard was read

### CLI-044

**The cluster id and public key are computed for each request**

- **Severity:** P4 Optional
- **Category:** CPU
- **Location:** shared/protocol/src/lib.rs:580,597 (`signed`)
- **State:** Open
- **Pull request:** None

Current code:

```rust
cluster::id(&self.token)
identity.public_key()
```

- **Evidence:** Proven by code.
- **Root cause:** Values that never change are not stored.
- **Complexity now:** O(1) hash and encoding per request
- **Complexity after:** O(1) read
- **Impact:** Very small next to the signature and the network.

Proposed fix:

Compute both in `with_identity` and keep them in the client.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Not needed alone; do it with other work in this file.
- **Confidence:** High (proven by code)

### CLI-045

**The follower opens the log file again each second**

- **Severity:** P4 Optional
- **Category:** Disk I/O
- **Location:** client/agent/src/follow.rs
- **State:** Open
- **Pull request:** None

Current code:

```rust
let mut file = File::open(&self.log)?;   // each look
```

- **Evidence:** Proven by code.
- **Root cause:** No state between two looks.
- **Complexity now:** O(1) open per second per command
- **Complexity after:** O(1) read
- **Impact:** Very small.

Proposed fix:

Keep the file open and read from the last offset.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Not needed alone.
- **Confidence:** High (proven by code)

### CLI-046

**Each WebAssembly task makes its own memory mapping**

- **Severity:** P4 Optional
- **Category:** CPU
- **Location:** client/runtime/src/lib.rs:80-153
- **State:** Open
- **Pull request:** None

Current code:

```rust
Config::new()   // on-demand allocation
```

- **Evidence:** Proven by code: no pooling allocator.
- **Root cause:** The default of Wasmtime.
- **Complexity now:** One map and unmap per task
- **Complexity after:** One reset per task
- **Impact:** Matters only for tasks of a few milliseconds.

Proposed fix:

Measure `PoolingAllocationConfig` with one place per slot.

- **Risk:** Medium: address space limits on phones.
- **Effort:** Medium
- **Validation:** 1,000 empty tasks.
- **Confidence:** Low: needs a benchmark

### CLI-047

**The SDK looks for an existing job before each pure submit**

- **Severity:** P4 Optional
- **Category:** Network
- **Location:** sdk/python/synapse/cluster.py:253-254 (`_send`)
- **State:** Open
- **Pull request:** None

Current code:

```python
task_id = None if batch else self.tasks.existing(job_id)
```

- **Evidence:** Proven by code.
- **Root cause:** The check and the create are two calls.
- **Complexity now:** One more round trip per submit
- **Complexity after:** None, when the create call finds the job
- **Impact:** Small; one round trip.

Proposed fix:

Let `request_key` of the create call do it (see CLI-024).

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Requests per submit.
- **Confidence:** High (proven by code)

### CLI-048

**The end-to-end test leaves its folder and waits fixed times**

- **Severity:** P4 Optional
- **Category:** Disk I/O
- **Location:** tests/e2e/run.py:17,220,409
- **State:** Open
- **Pull request:** None

Current code:

```python
WORK = tempfile.mkdtemp(prefix="synapse-e2e-")
time.sleep(20)
```

- **Evidence:** Proven by code: no removal of `WORK`, and two fixed waits of 10 and 20 s.
- **Root cause:** Written for clean CI machines.
- **Complexity now:** 30 s and one folder per run
- **Complexity after:** Time of the event; no folder
- **Impact:** Slower CI and disk use on development machines.

Proposed fix:

Remove the folder with `atexit` when the test passed, and wait for a state instead of a time where the test does not prove that nothing happens.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Time of the job before and after.
- **Confidence:** High (proven by code)

### CLI-049

**The examples do not use the dependency cache**

- **Severity:** P4 Optional
- **Category:** Cache
- **Location:** examples/pipelines/web-build.yml, examples/pipelines/sharded-tests.yml
- **State:** Open
- **Pull request:** None

Current code:

```yaml
run: npm ci   # no `cache:`
```

- **Evidence:** Proven by code.
- **Root cause:** The examples are older than the feature or were kept short.
- **Complexity now:** O(dependencies) per run
- **Complexity after:** O(changes)
- **Impact:** Users copy a slow pattern.

Proposed fix:

Add `cache:` with a key made from the lock file, and one line of text about it.

- **Risk:** Low.
- **Effort:** Small
- **Validation:** Run the example twice.
- **Confidence:** High (proven by code)

### CLI-050

**Each running command is checked each 100 ms**

- **Severity:** P4 Optional
- **Category:** CPU
- **Location:** client/agent/src/shell.rs:20-21,116-117
- **State:** Open
- **Pull request:** None

Current code:

```rust
thread::sleep(wait);
wait = (wait * 2).min(POLL);   // POLL is 100 ms
```

- **Evidence:** Proven by code: 10 wake-ups per second per long command. #277 already removed the fixed waits of short tasks.
- **Root cause:** `try_wait` in a loop, because time limit, pause and stop are checked there too.
- **Complexity now:** O(time) per command
- **Complexity after:** O(events)
- **Impact:** Small, only while a command runs. The output of a tool installation (install.rs) has no limit until its end either.

Proposed fix:

Wait for the child in one thread and send the end through the channel that also carries stop and pause.

- **Risk:** Medium: the order of kill and wait matters.
- **Effort:** Medium
- **Validation:** Wake-ups with 12 commands of `sleep 600`.
- **Confidence:** High (proven by code)

## Infrastructure, dependencies, desktop and observability

### INF-001

**Actions cache is over its size limit**

- **Severity:** P2 Medium
- **Category:** CI cache
- **Location:** .github/workflows/docker-publish.yml:68 (`mode=max`); .github/workflows/desktop-bundle.yml (`cache: npm`)
- **Function:** Docker cache export
- **State:** In an open pull request
- **Pull request:** #285 (open), issue #282
- **Evidence:** Measured through the cache API: 10.47 GB active in 105 entries. BuildKit blobs take 7.40 GB (74 entries), npm caches 2.80 GB (14 entries).
- **Root cause:** Every image layer is exported with `mode=max`; desktop bundle saves an npm cache per release ref that no other ref can read.
- **Complexity now:** Cache size O(releases x layers)
- **Complexity after:** Bounded: dependency stage only
- **Impact:** The repository limit is 10 GB by default, so entries are evicted and any new cache competes with these.
- **Proposed fix:** PR #285 (open) bounds the Docker cache to the dependency stage and drops the npm cache. Delete the stale entries after merge.
- **Risk:** Low.
- **Effort:** Small (in PR).
- **Validation:** Read the cache usage again one week after merge.
- **Confidence:** Measured.

### INF-002

**Pull request CI compiles Rust from zero in every workflow**

- **Severity:** P2 Medium
- **Category:** CI
- **Location:** .github/workflows/tests.yml:36-39, e2e.yml, lint.yml, python-sdk.yml, browser-worker.yml, windows-shell.yml
- **Function:** Rust build steps
- **State:** In an open pull request
- **Pull request:** #285 (open), issue #282
- **Evidence:** No workflow has a Rust cache (proven). Measured jobs: tests 780-787 s (second step 311-333 s); e2e 501-581 s Linux and 933-1179 s Windows, of which build 311-403 s and 592-792 s; Windows shell 402-405 s; Python SDK 199-211 s twice.
- **Root cause:** No `target` cache. The PostgreSQL step selects `-p synapse-server`, which resolves features differently and builds again.
- **Complexity now:** Each run compiles the whole workspace
- **Complexity after:** Each run compiles what changed
- **Impact:** Long feedback time; about a dozen workflows start on one push.
- **Proposed fix:** PR #285 adds caches saved on master, cancels superseded runs and reuses the build for the PostgreSQL step. Note that `--workspace` there also runs every test a second time; filtering to the server tests would keep the build reuse without it.
- **Risk:** Low.
- **Effort:** Small (in PR).
- **Validation:** Compare job durations before and after on the same runners.
- **Confidence:** Measured; second-step cause needs confirmation in logs.

### INF-003

**Release time is set by the Intel macOS CLI build**

- **Severity:** P3 Low
- **Category:** Infrastructure
- **Location:** .github/workflows/release-downloads.yml (cli-macos matrix)
- **Function:** See the location
- **State:** In an open pull request
- **Pull request:** #285 (open), issue #282
- **Evidence:** Measured: macos-x86_64 build 1008 s and 1141 s; the next slowest job is Windows at 660-710 s.
- **Root cause:** Native build on the slowest runner, without cache.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Every client release waits about 17 to 19 minutes for one asset.
- **Proposed fix:** PR #285 cross-compiles it on the arm64 runner.
- **Risk:** Binary is checked under Rosetta, not on Intel hardware.
- **Effort:** Done in PR.
- **Validation:** Time of the next release.
- **Confidence:** Measured.

### INF-004

**Windows installer builds the CLI again and ships an unused example module**

- **Severity:** P3 Low
- **Category:** Infrastructure
- **Location:** .github/workflows/windows-installer.yml (Build step); .github/workflows/release-downloads.yml:800-802; packaging/windows/synapse.nsi:155
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** The release builds `x86_64-pc-windows-msvc` for the zip and `x86_64-pc-windows-gnu` for the installer (installer job 380-495 s). The installer copies `image-resize.wasm`; the generated `agent.cmd` never refers to it. Release assets: Synapse-Setup.exe 24.0 MB, Windows zip 13.5 MB.
- **Root cause:** Two independent Windows pipelines; an example file stayed in the installer.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Extra runner time, a larger download, and two Windows binaries with different toolchains to support.
- **Proposed fix:** Package the msvc artifact in NSIS; remove the example module.
- **Risk:** The installer check must still pass; a user may rely on the sample file.
- **Effort:** Small.
- **Validation:** check.ps1 on the new installer; compare asset sizes.
- **Confidence:** Proven by code; the share of the size difference due to each cause needs a build.

### INF-005

**No release profile for the shipped binary**

- **Severity:** P2 Medium
- **Category:** Build
- **Location:** Cargo.toml (no `[profile.release]`); Dockerfile:9
- **Function:** Release profile
- **State:** Open
- **Pull request:** None
- **Merged id:** CLI-039
- **Evidence:** The root manifest sets no `lto`, `codegen-units` or `strip`. Measured: image binary layer 16.0 MB compressed; CLI archives 13.5-15.6 MB. The example task and the desktop app set their own profile.
- **Root cause:** Cargo defaults.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Larger downloads and image; possible CPU cost from missing cross-crate inlining.
- **From CLI-039:** Location: Cargo.toml (workspace). Proven by code. Larger download and maybe slower code. The CLI also holds the server. Proposed there: the same profile
- **Proposed fix:** Try `lto = "thin"`, `codegen-units = 1`, `strip = "debuginfo"`. Do not strip symbols: error reports need function names (INF-026).
- **Risk:** Longer release builds; link memory on small runners.
- **Effort:** Small.
- **Validation:** Benchmark size, build time and `synapse-bench` run before and after.
- **Confidence:** Proven by code; benefit needs benchmark.

### INF-006

**Image is published for linux/amd64 only**

- **Severity:** P3 Low
- **Category:** Infrastructure
- **Location:** .github/workflows/docker-publish.yml:60
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** `platforms: linux/amd64`. CLI archives exist for linux-aarch64; the docs name Raspberry Pi as a node.
- **Root cause:** Single-platform build.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** ARM boards and ARM servers cannot run the server image natively.
- **Proposed fix:** Build arm64 on the arm runner from the same Dockerfile and publish a manifest list.
- **Risk:** More release minutes.
- **Effort:** Medium.
- **Validation:** Pull and smoke test on arm64.
- **Confidence:** Proven by code.

### INF-007

**Most of the image is the base system**

- **Severity:** P4 Optional
- **Category:** Infrastructure
- **Location:** Dockerfile:11
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** Measured compressed layers of 0.18.2: 28.25 MB base, 3 KB user setup, 16.01 MB binary; 44.3 MB total.
- **Root cause:** `debian:bookworm-slim` runtime.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Pull time and disk on small hosts.
- **Proposed fix:** Evaluate `gcr.io/distroless/cc-debian12` with a non-root user.
- **Risk:** No shell for `docker exec` debugging; the state directory must be created another way.
- **Effort:** Small.
- **Validation:** Compare sizes and run the Docker smoke test.
- **Confidence:** Sizes measured; gain needs a build.

### INF-008

**No container health check; platform probe is liveness only**

- **Severity:** P2 Medium
- **Category:** Reliability
- **Location:** Dockerfile:18-24; platform.toml:30 (`health = "/"`); server/src/routes.rs (`service`)
- **Function:** service (route `/`)
- **State:** Open
- **Pull request:** None
- **Evidence:** The image has no `HEALTHCHECK`. `GET /` returns a constant with name and version, without touching state or database. No readiness route exists.
- **Root cause:** No health design beyond process up.
- **Complexity now:** No check of state or database
- **Complexity after:** O(1) check with a time limit
- **Impact:** A server that is stalled on its lock or on the database still passes.
- **Proposed fix:** Add a readiness route that checks the journal writer and state lock with a short timeout, and a `HEALTHCHECK` (a CLI subcommand, since the image has no curl).
- **Risk:** A strict probe can cause restart loops, which lose in-memory state.
- **Effort:** Small to medium.
- **Validation:** Stop the database in a test and observe the probe.
- **Confidence:** Proven by code.

### INF-011

**Default limits are large for a small machine and examples set no resource limit**

- **Severity:** P2 Medium
- **Category:** Memory
- **Location:** docs/deployment.md:165-188; docs/tutorial-self-host.md; platform.toml:21-31
- **Function:** Default limits
- **State:** Open
- **Pull request:** None
- **Evidence:** Defaults: 1024 MB stored files plus 256 MB in flight, up to 50000 tasks, all held in memory with or without a database. The Docker, systemd and platform examples set no memory limit or log rotation.
- **Root cause:** Defaults sized for a shared server; docs state the formula but give no small profile.
- **Complexity now:** Memory O(stored files + uploads in flight + tasks), 1.25 GiB of payload by default
- **Complexity after:** Same order, with a bound chosen for the machine
- **Impact:** On a 1 GB host the process can be killed for memory before it refuses work.
- **Proposed fix:** Document a small-machine profile (lower `--max-total-mb`, `--max-inflight-mb`, `--max-total-tasks`) with `--memory` or `MemoryMax`, or derive defaults from available memory.
- **Risk:** Lower limits refuse large inputs.
- **Effort:** Small.
- **Validation:** Load test under a memory limit.
- **Confidence:** Configuration proven; out-of-memory threshold needs benchmark.

### INF-012

**Toolchain is not pinned in one place**

- **Severity:** P3 Low
- **Category:** Infrastructure
- **Location:** Dockerfile:1; .github/workflows/lint.yml:12; README.md:43
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** Docker builds with 1.98, lint with 1.101.0, other workflows and releases with the runner default. There is no `rust-toolchain.toml`.
- **Root cause:** Versions chosen per file.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Releases change compiler with the runner image; caches are invalidated at each runner update; size and speed comparisons are not reproducible.
- **Proposed fix:** Add `rust-toolchain.toml` and use it everywhere, with a separate MSRV check if wanted.
- **Risk:** Manual toolchain updates.
- **Effort:** Small.
- **Validation:** Versions printed by each workflow match.
- **Confidence:** Proven by code.

### INF-013

**Desktop release compiles and runs the full test suite in release mode before bundling**

- **Severity:** P3 Low
- **Category:** Infrastructure
- **Location:** .github/workflows/desktop-bundle.yml (`cargo test --release --locked`)
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** Measured: 362-560 s on Linux and Windows, 1190-1404 s on the former Intel macOS job, before bundle steps of 77-264 s. Each matrix leg also builds the dashboard.
- **Root cause:** Test and packaging share one job without cache.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Slow releases.
- **Proposed fix:** Run desktop tests on pull requests; keep a smoke check at release, or cache the target directory.
- **Risk:** Less coverage on the exact release tree.
- **Effort:** Small.
- **Validation:** Compare bundle job time.
- **Confidence:** Measured.

### INF-014

**Some jobs have no timeout**

- **Severity:** P4 Optional
- **Category:** Infrastructure
- **Location:** .github/workflows/trivy.yml, gitflow.yml, conventional-commit.yml
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** No `timeout-minutes`.
- **Root cause:** Omission.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** A hung job holds a runner up to the 6 h default.
- **Proposed fix:** Add short timeouts.
- **Risk:** None.
- **Effort:** Trivial.
- **Validation:** Lint the workflows.
- **Confidence:** Proven by code.

### INF-015

**Wasmtime runs with every default feature**

- **Severity:** P2 Medium
- **Category:** Dependencies
- **Location:** client/runtime/Cargo.toml:10-11; client/runtime/src/lib.rs:14-15,82-116
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** Code uses core modules and WASI preview 1 only. Defaults add component-model-async, cache, profiling, threads, stack-switching, coredump, garbage collectors, pooling allocator, debug features and WASI p2/p3. In the lock file, 54 packages are reachable only through wasmtime and 7 more only through wasmtime-wasi.
- **Root cause:** Default features.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Build time and binary size of every CLI, image and desktop build.
- **Proposed fix:** `default-features = false` with the needed set (`runtime`, `cranelift`, `std`, `parallel-compilation`, what `p1` requires) and `wasmtime-wasi` with only `p1`. `p1` still enables `p2`, so component-model and async stay.
- **Risk:** Runtime tests use text-format modules, which need `wat`; dropping it also changes what is accepted as a module. `backtrace` affects trap messages.
- **Effort:** Small to medium.
- **Validation:** Build both ways; compare size and time; run runtime and worker tests.
- **Confidence:** Features proven; gain needs benchmark.

### INF-016

**One binary carries the server, the agent and the sandbox**

- **Severity:** P3 Low
- **Category:** Dependencies
- **Location:** client/cli/Cargo.toml:14-23
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** `synapse-cli` depends on both `synapse-server` (bundled SQLite, PostgreSQL client, SMTP, axum) and `synapse-agent` (Wasmtime).
- **Root cause:** Single-binary product decision.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** The server image carries Wasmtime; agent-only machines carry the server.
- **Proposed fix:** Optional cargo features with a full default, and a server-only image build.
- **Risk:** Feature matrix to test.
- **Effort:** Medium.
- **Validation:** Measure the size of each variant.
- **Confidence:** Structure proven; size gain needs benchmark.

### INF-017

**Duplicate crate versions in lock files**

- **Severity:** P4 Optional
- **Category:** Dependencies
- **Location:** Cargo.lock; client/desktop/Cargo.lock
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** Workspace: 455 packages, 28 names with more than one version (31 extra entries). Desktop: 664 packages, 52 names (58 extra). `sha2`, `hmac`, `digest` and `rand_core` appear twice, partly because `tokio-postgres` uses the newer line. Lock entries include optional and platform crates that may not be compiled.
- **Root cause:** Ecosystem transition.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Some extra build time and size.
- **Proposed fix:** Follow upstream; move own crates to the newer digest line when `ed25519-dalek` allows.
- **Risk:** Signature compatibility tests needed.
- **Effort:** Small, later.
- **Validation:** `cargo tree -d` on a build machine.
- **Confidence:** Measured from lock files.

### INF-018

**Unused `serde` dependency in the CLI, and an image codec for a test-data command**

- **Severity:** P4 Optional
- **Category:** Dependencies
- **Location:** client/cli/Cargo.toml:15,17
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** No `serde`, `Serialize` or `Deserialize` appears in client/cli/src. `image` is used for `gen-images`; 11 lock packages are reachable only through it (the bench crate uses it too).
- **Root cause:** Leftover and convenience command.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Negligible for `serde` (still linked through other crates); small size cost for `image`.
- **Proposed fix:** Remove `serde`; put `gen-images` behind a feature.
- **Risk:** None for serde.
- **Effort:** Trivial.
- **Validation:** Build and run clippy.
- **Confidence:** serde proven; image size needs benchmark.

### INF-019

**Desktop is a separate workspace with its own lock**

- **Severity:** P4 Optional
- **Category:** Dependencies
- **Location:** client/desktop/Cargo.toml:8; .github/workflows/desktop-bundle.yml
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** Shared crates are compiled and locked twice; the bundle job runs `cargo update --workspace` before building.
- **Root cause:** Tauri isolation.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Longer CI and dependency drift between CLI and desktop.
- **Proposed fix:** Keep separate, but share a target cache and check that common versions match.
- **Risk:** Low.
- **Effort:** Small.
- **Validation:** Compare common versions in both locks.
- **Confidence:** Proven by code.

### INF-022

**AppImage is more than five times the deb**

- **Severity:** P3 Low
- **Category:** Packaging
- **Location:** client/desktop/tauri.conf.json; .github/workflows/desktop.yml
- **Function:** AppImage bundle
- **State:** Open
- **Pull request:** None
- **Evidence:** Measured assets of client/v0.18.2: AppImage 94.0 MB, deb 17.3 MB, Windows setup 11.4 MB.
- **Root cause:** AppImage bundles the WebKitGTK stack (expected for the format; not inspected).
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Large download for Linux users.
- **Proposed fix:** Offer the deb first in docs and downloads; inspect the AppImage for removable content.
- **Risk:** Removing libraries breaks portability.
- **Effort:** Small.
- **Validation:** List the AppImage content.
- **Confidence:** Sizes measured; cause needs inspection.

### INF-025

**Logs are unstructured print statements**

- **Severity:** P3 Low
- **Category:** Observability
- **Location:** server/src/lib.rs:87,120,156-158; server/src/nodes.rs:57; client/agent/src/lib.rs
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** `println!` and `eprintln!` only: no timestamp, level, filter or request identifier. The server does not log refused or slow requests.
- **Root cause:** No logging layer.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Incidents are hard to correlate, and the container runtime must add the time.
- **Proposed fix:** Adopt `tracing` with a level filter and optional JSON; keep the current lines at info.
- **Risk:** Scripts and tests match some agent log texts (tests/e2e/run.py).
- **Effort:** Medium.
- **Validation:** e2e suite passes; lines have time and level.
- **Confidence:** Proven by code.

### INF-026

**Release builds may send stacks without names or lines**

- **Severity:** P3 Low
- **Category:** Observability
- **Location:** client/desktop/Cargo.toml:33-34; Cargo.toml; docs/privacy.md:285
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** The desktop sets `strip = true`, which removes symbols used to resolve frames. CLI releases build without debug information, so file and line are likely absent although the privacy page lists them.
- **Root cause:** Size setting chosen without the crash report need.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Panic reports from desktop users may be unreadable.
- **Proposed fix:** Use `strip = "debuginfo"` or upload debug files to Sentry at release.
- **Risk:** Larger desktop binary.
- **Effort:** Small.
- **Validation:** Trigger a test panic in a release build and read the event.
- **Confidence:** Needs verification with a real event.

### INF-027

**Request sampling spends most of its data on polling routes**

- **Severity:** P2 Medium
- **Category:** Observability
- **Location:** server/src/routes.rs:86-99; shared/telemetry/src/lib.rs:19,101-106
- **Function:** observe, sample rate
- **State:** Open
- **Pull request:** None
- **Evidence:** Every matched route is timed at a flat 10 percent, including `/v1/tasks/next` (held up to 50 s), heartbeats, usage reports and log long polls. gRPC streams are timed only to the response headers.
- **Root cause:** One sample rate for all routes.
- **Complexity now:** Samples O(all requests), polls included
- **Complexity after:** Samples O(requests that do work)
- **Impact:** Event quota goes to idle traffic; duration percentiles mix waiting with work.
- **Proposed fix:** Sample by route: none or very low for polls and heartbeats, higher for uploads, completion and translation; name the wait separately.
- **Risk:** Less data on poll routes.
- **Effort:** Small.
- **Validation:** Compare transaction counts by route.
- **Confidence:** Proven by code; volume share needs production data.

### INF-028

**Only status 500 is reported, and reports may group together**

- **Severity:** P3 Low
- **Category:** Observability
- **Location:** server/src/routes.rs:93-95; shared/telemetry/src/lib.rs:96-98,122-131
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** `broken_request` runs for 500 only; 503 and 507 refusals leave no trace. The stack is captured in the middleware, and Sentry groups by stack by default.
- **Root cause:** Report built where the response is seen, not where the error happens.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** Overload is invisible; failures of different routes can merge into one issue.
- **Proposed fix:** Count refusals in metrics (INF-024); set a fingerprint from method, route and status.
- **Risk:** The scrub step must keep the fingerprint.
- **Effort:** Small.
- **Validation:** Force two different 500s in a test project.
- **Confidence:** Code proven; grouping needs verification.

### INF-029

**Instrumentation allocates per request even without a Sentry project**

- **Severity:** P4 Optional
- **Category:** CPU
- **Location:** server/src/routes.rs:86-91; shared/telemetry/src/lib.rs:101-106
- **Function:** observe
- **State:** Open
- **Pull request:** None
- **Evidence:** `observe` builds two strings, formats a third and starts a transaction object for every request, with or without `SENTRY_DSN`.
- **Root cause:** No early exit.
- **Complexity now:** O(1) allocations per request, always
- **Complexity after:** None without a report address
- **Impact:** Small fixed overhead on a hot path.
- **Proposed fix:** Skip when no client is bound.
- **Risk:** None.
- **Effort:** Trivial.
- **Validation:** Micro benchmark.
- **Confidence:** Proven by code; cost needs benchmark.

### INF-030

**Reports are dropped silently when the sender is busy**

- **Severity:** P4 Optional
- **Category:** Observability
- **Location:** shared/telemetry/src/transport.rs:9-10,59
- **Function:** See the location
- **State:** Open
- **Pull request:** None
- **Evidence:** Queue of 30, one sender thread, 10 s timeout per post, `try_send` result ignored.
- **Root cause:** Deliberate non-blocking design without a counter.
- **Complexity now:** Not applicable
- **Complexity after:** Not applicable
- **Impact:** During an outage or burst, error reports are lost without a sign.
- **Proposed fix:** Count drops and expose the count; keep it non-blocking.
- **Risk:** None.
- **Effort:** Trivial.
- **Validation:** Unit test with a blocked endpoint.
- **Confidence:** Proven by code.
