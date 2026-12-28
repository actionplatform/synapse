# API analysis

Commit read: `3cd5854`. Nothing was measured: each statement below is proven by code unless it says *needs benchmark*. Ids point to [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

Letters: T retained tasks of the cluster, N nodes, J jobs, W workflows, C clusters.

## Summary

- The API answers from memory, so no endpoint waits for a query. Writes wait for one durable commit.
- The cost of most endpoints grows with the retained history of the cluster, not with the answer, because the state has few indexes (SRV-002, SRV-004, SRV-017, SRV-024).
- The largest gains for a client are: a page of tasks instead of all of them (SRV-024), one request for many tasks (SRV-031), and compression (#304).

## Cost of every request

| Step | Cost | Finding |
|---|---|---|
| Labels of the metric | A few short texts | SRV-048 |
| Identity: owner or node | O(1) lookups in the registry | none |
| Identity: application | O(applications of the server), under the store lock | SRV-007 |
| Rate by address and by cluster | O(1) | none |
| Signature of a node | SHA-256 of the body, one signature check, one nonce | SRV-040, SRV-047 |
| Body | Read whole before the handler, with a reservation for uploads | SRV-039 |
| Changes | Commit wait after the store lock is released | SRV-006, SRV-013 |

## Endpoints

The column *Write* tells whether the answer waits for a commit.

### Accounts and applications

| Endpoint | Cost in the handler | Write | Finding |
|---|---|---|---|
| POST /v1/sessions | Owner by email, one password hash (two at a time) | yes | SRV-041, SRV-034 |
| POST /v1/sessions/claim, /end, /share | O(1) | yes, except share | SRV-034 |
| POST /v1/password, /forgot, /reset, /local | One password hash, or one mail | yes | SRV-041 |
| POST /v1/cluster | Owner by email, one password hash | yes | SRV-041 |
| GET /v1/cluster | O(1); O(T) for an application | no | SRV-037 |
| POST /v1/applications, /rules, /revoke | O(applications), O(T) | yes | SRV-009 |
| GET /v1/applications | O(applications x T) | no | SRV-037 |

### Nodes

| Endpoint | Cost in the handler | Write | Finding |
|---|---|---|---|
| POST /v1/agents/register | O(nodes), plus the recount | yes | SRV-002, SRV-009 |
| POST /v1/agents/usage | O(1), every 5 s for each node | no | SRV-001 |
| POST /v1/agents/pause, /labels, /install, /leave | O(1) to O(N + T) | yes, except pause | SRV-009 |
| POST /v1/nodes/{key}/install, /revoke, /drain, /resume; PUT /limits | O(N) | yes | SRV-009 |
| GET /v1/nodes | O(N x (T + trust)), 60 samples per node | no | SRV-023 |

### Files

| Endpoint | Cost in the handler | Write | Finding |
|---|---|---|---|
| PUT /v1/modules, /v1/files, /v1/projects | Hash and store of the bytes, sum of the storage | yes | SRV-002, SRV-021, SRV-027 |
| POST /v1/files/missing | O(digests asked), at most 10,000 | yes | none |
| GET /v1/modules/{sha} | O(T) for a node; shared bytes, no copy | no | SRV-022 |
| POST /v1/projects/{sha}/files | O(T) for a node; copies the answer | no | SRV-022, SRV-026 |
| PUT and GET /v1/tasks/{id}/inputs/{name}, /outputs/{name} | O(1), plus the recount on PUT | PUT only | SRV-002, SRV-016 |

### Tasks

| Endpoint | Cost in the handler | Write | Finding |
|---|---|---|---|
| POST /v1/tasks | O(T + C), O(files) with a project | yes | SRV-008, SRV-015, SRV-017, SRV-031 |
| POST /v1/tasks/{id}/ready, /release | O(1), wakes all nodes | yes | SRV-009 |
| GET /v1/tasks/next | O(T) or more for each pass, one pass per second | when a task is given | SRV-004, SRV-010, SRV-011, SRV-028 |
| POST /v1/tasks/{id}/heartbeat | O(1), every 10 s | no | SRV-001 |
| POST /v1/tasks/{id}/complete | O(T + workflows) | yes | SRV-002, SRV-019, SRV-044 |
| GET /v1/tasks/{id} | O(1) | no | none |
| POST /v1/tasks/{id}/log | O(C + T + 64 KiB), wakes all readers | no | SRV-025 |
| GET /v1/tasks/{id}/log | O(size of the log) | no | none |

### Jobs, history and workflows

| Endpoint | Cost in the handler | Write | Finding |
|---|---|---|---|
| GET /v1/jobs | O(10 x T) | no | SRV-024 |
| GET /v1/jobs/{id} | O(T), all the tasks of the job in the answer | no | SRV-024 |
| POST /v1/jobs/{id}/cancel | O(T) | yes | SRV-002 |
| GET /v1/history | O(log J + page); O(J) with a filter that matches little | no | SRV-038 |
| GET /v1/history/{job}, /tasks, /tasks/{task} | O(tasks of the job), pages of at most 100 | no | none |
| GET /v1/history/{job}/tasks/{task}/log | O(64 KiB), long poll | no | SRV-025 |
| POST /v1/workflows | Body of up to 8 MiB, checks under the lock | yes | SRV-027, SRV-017 |
| POST /v1/workflows/translate | Limited work outside the runtime | no | SRV-050 |
| GET /v1/workflows, /v1/workflows/{id} | O(W), O(stages) | no | none |
| POST /v1/workflows/{id}/cancel | O(T) | yes | SRV-002 |

### Pages and gRPC

| Endpoint | Cost in the handler | Finding |
|---|---|---|
| GET / | Constant; does not tell whether the database answers | SRV-032 |
| GET /join, /worker/{path} | Files built into the server, sent whole each time | SRV-046 |
| gRPC work | One claim per take, one look per second per stream | SRV-010, SRV-028 |
| gRPC log | As the log endpoint, without a request for each chunk | SRV-025 |
| gRPC read, write | As the file endpoints, in parts | SRV-039 |

## Limits that exist

| Limit | Default |
|---|---|
| Body of an upload | 64 MiB |
| Body of a registration, a cluster, a password | 16 KiB |
| Body of a workflow | 8 MiB |
| Other bodies | 1 MiB |
| Uploads in flight | 256 MiB, with a share by cluster and by address |
| Requests | 12,000 per minute by address, 60,000 by cluster |
| Tasks | 2,000 by cluster, 50,000 by server |
| Storage | 256 MiB by cluster, 1 GiB by server |
| Page of the history | 100 rows |
| Long poll | 25 s |

A limit of tasks answers 429 and a rate answers 503. Both should carry `Retry-After`, so that clients wait the right time.

## Payloads

- `GET /v1/jobs/{id}` returns every task of the job on each poll. For a job of 2,000 tasks that is 2,000 objects for a client that often wants five counters. #306 adds a compact form for new clients.
- `GET /v1/nodes` repeats 60 samples per node. #306 adds `history=false`.
- Answers have no ETag, so a poll without news costs the same as one with news.
- #304 adds gzip in both directions. Its CPU cost on small answers *needs benchmark*.

## Idempotency

| Request | Safe to repeat | Note |
|---|---|---|
| POST /v1/tasks, /v1/workflows with `request_key` | yes | Search is O(T) (SRV-017) |
| POST /v1/tasks without a key | no | Creates a second task |
| PUT of modules, files, inputs, outputs | yes | By content or by name |
| POST /v1/tasks/{id}/ready | no | The second answer is a conflict |
| POST /v1/tasks/{id}/complete | no | The second answer is a conflict (SRV-044) |
| GET /v1/tasks/next | no | A lost answer holds the lease (SRV-028) |
| POST cancel | yes in effect | A finished job answers with a conflict |

## Order of work

1. Merge #304 and #306.
2. Index the state: SRV-007, SRV-017, SRV-022, SRV-024.
3. Pages and ETag for jobs (SRV-024), then a group submission (SRV-031).
4. Stream large answers (SRV-026) and parse large bodies off the runtime (SRV-027).

## What to measure

- p50, p95 and p99 of each endpoint with 100 and 2,000 retained tasks.
- Bytes of an answer for jobs of 10, 100 and 2,000 tasks, plain and compressed.
- Time to submit 2,000 tasks from a client with 20 ms of network delay.
