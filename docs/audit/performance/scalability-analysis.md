# Scalability analysis

Commit read: `3cd5854`. No load test exists. Each table says what is measured, estimated or unknown.

## Limits that apply before any performance limit

Defaults of the server. All can be raised by options, but none was tested above its default.

| Limit | One cluster | Server |
|---|---|---|
| Connected nodes | 50 | 2,000 |
| Retained tasks | 2,000 | 50,000 |
| Retained jobs | 100 | - |
| Stored files | 256 MiB | 1 GiB |
| Uploads in flight | 128 MiB | 256 MiB |
| Requests per minute | 60,000 | 12,000 for each address |
| Active servers | - | 1 (SRV-012) |

## Concurrent users

**Assumption:** each user owns one cluster with one connected node that runs one task at a time and keeps 20 tasks. A node reports its usage each 5 s and a heartbeat each 10 s, so one user causes 0.3 requests per second before any real work. Polls of open dashboards, submissions and transfers come on top.

| Users | Requests/s (estimated) | Tasks that the reaper visits each second (estimated) | Stored files per user at the default total | Fits the default limits | Response time |
|---|---|---|---|---|---|
| 10 | 3 | 200 | 102 MiB | Yes | Unknown |
| 100 | 30 | 2,000 | 10 MiB | Yes | Unknown |
| 1,000 | 300 | 20,000 | 1 MiB | Yes, with little storage for each user | Unknown |
| 10,000 | 3,000 | 200,000 | 105 KiB | No: nodes and tasks | Unknown |
| 100,000 | 30,000 | 2,000,000 | 11 KiB | No | Unknown |
| 1,000,000 | 300,000 | 20,000,000 | 1 KiB | No | Unknown |

### Reading of the table

| Users | Judgement | What has to change |
|---|---|---|
| 10 to 100 | Expected to work. Two phones were measured on the hosted server, nothing larger | Nothing |
| 1,000 | Possible inside the limits. Not tested | SRV-002, SRV-003, SRV-004, SRV-007, and a load test |
| 10,000 | Not supported by default | Higher limits, SRV-001, SRV-005, SRV-009, SRV-010, CLI-027 |
| 100,000 | Not possible with one lock and one process as the source of truth (judgement, not measured) | SRV-012, SRV-013, SRV-016 |
| 1,000,000 | Needs another design of state and placement | Clusters divided between many servers. No plan is given, because no evidence supports one |

## Other shapes of load

| Load | What grows | Standing | Finding |
|---|---|---|---|
| 50 idle nodes, one slot each, 2,000 retained tasks in one cluster | 100,000 task visits per second | Estimated from the code | SRV-004, SRV-010 |
| 1,000 idle nodes | 200 usage reports per second | Estimated | CLI-027 |
| 100 nodes with 12 slots after a restart of the server | 1,200 polls in each 3 s, in step | Estimated | CLI-013 |
| One CLI that waits for a job of 2,000 tasks | 526,901 bytes for each poll, about 1 MB/s at two polls per second | Estimated from representative records | CLI-021, SRV-024 |
| Submission of 1,000 files at 50 ms per round trip | 1,500 requests in sequence, 75 s of waiting | Estimated | CLI-012 |
| One compute job on two phones instead of one | 1.19 to 2.01 times faster than the faster phone | Measured, #311 | [benchmarks.md](benchmarks.md) |
| Lock wait, commit time, claims per second | - | Unknown | SRV-032 |

## Writes to the database

A new task is three statements (SRV-015), and PostgreSQL needs about two round trips for each statement (SRV-006). A full batch of 256 new tasks is then about 1,536 round trips.

| Delay to the database | One full batch now (estimated) | New tasks per second, from the delay only (estimated) |
|---|---|---|
| 0.2 ms | 0.3 s | about 830 |
| 1 ms | 1.5 s | about 170 |
| 5 ms | 7.7 s | about 33 |

The time of the database itself is not included, so real numbers are lower. #286 reduces the round trips to about one for each 64 statements. Neither side was measured. SQLite has no network delay; its rate is unknown.

## Large data

| Volume | Result | Standing |
|---|---|---|
| Up to 1 GiB of files | Fits the default. All of it is in memory and is loaded at each start | Proven by code; the start time is unknown |
| 10 GiB of files | Needs a higher limit and the same amount of memory | Proven by code |
| 100 GiB and more | Not practical before SRV-005 and SRV-016 | Judgement |
| One file above 64 MiB | Refused by default, after the transfer over HTTP | Proven by code, CLI-011 |
| 50,000 retained tasks | Default maximum | Not tested |
| 1e6 rows of tasks | The start reads all rows, and the scans run under the lock | Unknown time; [database-analysis.md](database-analysis.md) |
| 1e7 rows and more | Not practical with this design | Judgement |

## Vertical and horizontal

- **Up:** more memory raises what can be stored. More cores help signatures, hashes, compression and translation, but not changes of state (SRV-001).
- **Out, nodes:** work is pulled, so nodes can be added up to the limits. The server pays for each new node (SRV-009, SRV-010).
- **Out, servers:** not possible today (SRV-012). Independent servers with separate clusters are the only way to divide load now.
