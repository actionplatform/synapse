# Dashboard

The server serves a built-in web dashboard. There is nothing to install: it is a single HTML page embedded in the binary (`crates/server/src/dashboard.html`).

## Opening it

```text
http://SERVER_ADDRESS:7878/
```

The first visit shows a login box. Enter the admin token of your cluster (create one with `synapse token`). The page shows only that cluster. The browser stores it in `localStorage` and the page uses it to call the API. A value that is not an admin token shows an error and asks again. A new admin token opens an empty cluster, so check the token if your nodes are missing.

## What it shows

**Summary tiles**

- Active nodes out of total
- Total CPU cores across nodes
- Total RAM
- Tasks running now
- Tasks completed

**Nodes**

A node whose results were refused by [validation](scheduling-and-reliability.md#validating-results) shows how many. One card per agent: name, state badge (`online`, `busy`, `unknown`, `lost`), OS, architecture, cores, memory, tasks running, tasks completed and how long ago it was last seen.

**Jobs**

The 10 most recent jobs. For each job:

- A progress bar split into done, running, pending and failed
- Counts such as `8/8 completed`
- A chip per task showing id, status, which node ran it, how long it took and the attempt number when a task was retried. A task that waits for its next attempt shows the time left, a quarantined or validated one says so, and the last outcome appears when you point at the chip

The dashboard does not show task logs. Read them with [`GET /v1/tasks/{id}/log`](protocol-api.md#get-v1tasksidlog).

Chip colours: green is done, amber is running, blue is pending or staging, red is failed.

## Refresh

The page polls the API every second and shows `updated HH:MM:SS` in the corner. If the server is unreachable it shows `no connection to the server` and keeps trying.

## Under the hood

The dashboard uses the same authenticated API as the CLI:

| Request | Used for |
|---|---|
| `GET /v1/nodes` | Node cards and tiles |
| `GET /v1/jobs` | Job list |

The page itself (`GET /`) is served without authentication, but contains no data. Everything sensitive is behind the token.

## Joining from a browser

The dashboard only shows the cluster. To make a browser work for it, open `/join` with the join token. See [Browser worker](browser-worker.md).

## Limits

- The token is kept in the browser's `localStorage`. Do not use the dashboard on a shared computer.
- There is no history. Finished jobs are deleted after the retention time and without a [database](deployment.md#keeping-the-state-in-postgresql) all jobs disappear when the server restarts. Also, only the 10 most recent are listed.
- The dashboard is read-only. It cannot submit or cancel jobs.
