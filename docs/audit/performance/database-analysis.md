# Database analysis

Commit read: `3cd5854`. Nothing was measured: each statement below is proven by code unless it says *needs benchmark*. Ids point to [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

## Summary

- The database is a journal of the memory. The server reads it once, at start, and answers every request from memory.
- One writer applies all changes in order, through one connection (PostgreSQL) or one file (SQLite, WAL, `synchronous = FULL`). There is no pool, and no request runs a query.
- Because of this, slow queries are not the problem today. The problems are the length of a commit (SRV-006, SRV-015), the shared order (SRV-013), and the size of the state in memory and at start (SRV-005).

## Path of a write

1. A handler changes the memory under the store lock and records a change in a channel.
2. The writer takes up to 256 messages and sends them as one transaction. This group commit is a good design: many requests share one durable commit.
3. The handler answers after `journal.saved()`, so an answer means that the change is durable.

| Property | State | Finding |
|---|---|---|
| Transaction size | 256 messages, no limit in bytes | SRV-033 |
| Refused change | The batch runs again, one change per transaction | SRV-033, SRV-045 |
| Order | One for the server | SRV-013 |
| Prepared statements | Not kept in PostgreSQL; 16 kept in SQLite for about 25 texts | SRV-006, SRV-035 |
| Lost connection | Connects again with a pause of 500 ms, for up to 60 s | none |
| Second server | Kept out by an advisory lock and a generation number | SRV-012 |
| Depth of the queue | Not visible | SRV-014 |

## Statements at start

Ten SELECT statements in `server/src/database.rs:54-177`. All of them read the full table by design, so an index does not help.

| Table | Rows bounded by (default limits) | Bytes bounded by |
|---|---|---|
| clusters | 20,000 clusters | small rows |
| sessions | 100 per cluster | small rows |
| applications | 100 per cluster | rules as JSON |
| nodes | 20,000 node keys, 500 per cluster | installs as JSON |
| modules, with data | storage of the server | 1 GiB, shared with blobs |
| trust | nodes x modules | small rows |
| jobs | 100 per cluster | small rows |
| tasks | 2,000 per cluster, 50,000 per server | spec, events and votes as JSON |
| workflows | jobs of the cluster | spec as JSON |
| blobs, with data | storage of the server | 1 GiB, shared with modules |

## Statements of the writes

All in `server/src/database/statement.rs`.

| Change | Statements | Condition | Index | Finding |
|---|---|---|---|---|
| Cluster | 1 upsert | primary key | yes | none |
| Session | insert, after the row of the cluster | primary key | yes | none |
| DropSession | 1 delete | `id` | yes | none |
| ForgetSessions of a cluster | 1 delete | `cluster_id` | no | SRV-034 |
| ForgetSessions by age | 1 delete | `expires_at` | no | SRV-034 |
| Application, Node, Workflow, Module | upsert, after the row of the cluster | primary key | yes | SRV-015 |
| ForgetNodes | 1 delete | `seen_at` | no | SRV-034 |
| DropModule | 1 delete, cascade to trust | primary key; the cascade uses `(cluster_id, module)` | SQLite only | SRV-034 |
| NewTask | 3: cluster, job, task | primary key | yes | SRV-015 |
| Task | 1 update, and a delete of old blobs | primary key | yes | SRV-036 |
| File | insert from select, upsert | primary key | yes | SRV-016 |
| Trust | insert from select, upsert | primary key | yes | none |
| DropTrust | 1 delete | `(cluster_id, node)`, start of the primary key | yes | none |
| DropJob | 1 delete, cascade to tasks and blobs | primary key, `tasks_job`, primary key of blobs | yes | SRV-016 |

There are no joins, no N+1 reads, no OFFSET and no sort in the database. The N+1 pattern exists in the writes: N new tasks send 3N statements.

## Indexes

Present: the primary keys, `clusters_email (email)` and `tasks_job (cluster_id, job_id)`; `trust_module (cluster_id, module)` in SQLite only. Proposed:

```sql
CREATE INDEX IF NOT EXISTS sessions_cluster ON sessions (cluster_id);
CREATE INDEX IF NOT EXISTS sessions_expires ON sessions (expires_at);
CREATE INDEX IF NOT EXISTS nodes_seen ON nodes (seen_at);
CREATE INDEX IF NOT EXISTS trust_module ON trust (cluster_id, module);
```

No index is unused by the code. The gain is not visible with few rows and needs a benchmark with many.

## Retention

- Finished work leaves after 24 hours by default, and earlier when a limit is reached. The same step removes it from memory and from the database, so no table grows for ever.
- Exceptions: rows of owners stay by design, and rows of node keys leave only when another key arrives.
- The search for old work costs more than its removal (SRV-003).
- PostgreSQL keeps dead rows after updates. `clusters.next_task` and the rows of tasks are updated often, so autovacuum must keep up. *Needs benchmark.*

## Behaviour by number of rows

Total rows of tasks in the server. The limits must be raised above 50,000.

| Rows | Start | Memory | Writes |
|---|---|---|---|
| 1e3 | One full read | Follows the files, not the rows | Commit time is the round trips |
| 1e4 | One full read | Same | Same |
| 1e5 | Above the default limit; the full read starts to show (*needs benchmark*) | Rows and their JSON count | Unindexed deletes start to cost (*needs benchmark*) |
| 1e6 | The outage of a restart follows the full read | All rows in one process, and scans under the lock (SRV-003, SRV-004) | Needs the indexes above |
| 1e7 | Not practical with this design | Not practical | Needs batched deletes |
| 1e8 | Not possible in one process | Not possible | Needs partitions by cluster or by time |

The write path uses primary keys, so it grows as O(log n). The start and the memory grow as O(n). SRV-005 is the condition for any row above 1e5.

## Order of work

1. Merge #286 (SRV-006), then measure the commit time.
2. Add the metrics (SRV-014, SRV-032) and the indexes (SRV-034).
3. Send new tasks as one statement per batch (SRV-015).
4. Move the bytes of the files out of the rows (SRV-016) and read them on demand (SRV-005).
5. Split the order by cluster (SRV-013), then the servers by cluster (SRV-012).

## What to measure

- Commit time by size of the batch and by network delay.
- Start time and resident memory by number of rows and bytes.
- WAL bytes per finished task.
- `EXPLAIN (ANALYZE, BUFFERS)` of the deletes without an index.
