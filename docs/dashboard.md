# Dashboard

The server serves a built-in web dashboard. There is nothing to install: it is a single HTML page embedded in the binary (`crates/server/src/dashboard.html`).

## Opening it

```text
http://SERVER_ADDRESS:7878/
```

The first visit shows a login box. Enter the server token. The browser stores it in `localStorage` and the page uses it to call the API. An invalid token shows an error and asks again.

## What it shows

**Summary tiles**

- Active nodes out of total
- Total CPU cores across nodes
- Total RAM
- Tasks running now
- Tasks completed

**Nodes**

One card per agent: name, state badge (`online`, `busy`, `unknown`, `lost`), OS, architecture, cores, memory, tasks running, tasks completed and how long ago it was last seen.

**Jobs**

The 10 most recent jobs. For each job:

- A progress bar split into done, running, pending and failed
- Counts such as `8/8 completed`
- A chip per task showing id, status, which node ran it, how long it took and the attempt number when a task was retried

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

## Limits

- The token is kept in the browser's `localStorage`. Do not use the dashboard on a shared computer.
- There is no history. Jobs disappear when the server restarts, and only the 10 most recent are listed.
- The dashboard is read-only. It cannot submit or cancel jobs.
