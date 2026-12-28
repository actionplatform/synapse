# Frontend analysis

## Scope

The repository holds no web frontend source. The desktop app is a Tauri window around the dashboard of another repository (pinned by `client/desktop/dashboard.ref`), so bundle size, rendering, polling intervals and the screens were **not audited**. The browser worker under `server/` belongs to another part of this audit.

Read here: `client/desktop/src` (main, gateway, session, network, docker, settings), Tauri configuration and manifests.

## How the app serves the screens

A loopback server on a random port serves embedded assets, forwards `/v1` to the cluster with streamed bodies and one shared HTTP client, and handles `/desktop/*` control calls guarded by a per-start key. Server or agent runs in the same process.

## Findings

- INF-020: long operations hold the session lock that async handlers also take.
- INF-021: static assets marked `no-store`.
- INF-022: AppImage 94.0 MB against 17.3 MB deb.
- INF-023: synchronous cleanup before the window.

Smaller points, proven by code: the forwarder has no timeout, so a silent upstream holds a request until the connection ends; every `/desktop/state` call takes a blocking task and lists network interfaces when a shared server runs; every `/desktop/docker` call starts a `docker` process. Their cost depends on how often the dashboard calls them, which needs the other repository.

## Needs benchmark

Start to first paint, idle CPU and memory of the app in each mode, request rate of the dashboard, latency added by the forwarder.
