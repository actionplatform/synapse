# Observability analysis

## What exists

| Signal | State |
|---|---|
| Logs | `println!` and `eprintln!` (INF-025) |
| Metrics | none for the server (INF-024). Node CPU and memory are reported by agents and the last 60 reports are kept in memory |
| Error reports | Sentry for panics, stop of agent or server, status 500 |
| Tracing | 10 percent of server requests, only with `SENTRY_DSN` |
| Health | `GET /`, liveness only (INF-008) |
| Task history | job, task and event routes with timings |

## Sentry

Privacy is strict: default integrations off, no breadcrumbs, event rebuilt in `before_send`, paths reduced to file names, client reports opt-out, nothing sent from source builds. Sending runs on its own thread with a bounded queue, so it does not block requests; a panic waits up to 2 s to flush. Points to fix: INF-026 to INF-030.

## Missing to watch performance in production

- Request rate, latency and errors per route pattern, without long-poll wait.
- Tasks pending, running and failed; time from queued to started; lease losses and retries.
- Stored bytes and task count against limits; refusals by reason.
- Journal backlog, write latency and database errors.
- State lock wait and hold time; runtime blocking threads.
- Process memory, CPU and open connections; event loop delay.
- Agent side: module compile time, transfer time and size, execution time apart from overhead.
- CI and release: tracked duration and artifact size per release, so regressions show.

## Needs benchmark

Overhead of the request middleware, share of transaction volume taken by polling routes, cost of metrics gauges under the state lock.
