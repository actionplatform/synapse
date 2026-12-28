# Dependencies analysis

Method: all manifests, the three lock files (parsed), and a text search of each crate's sources for its direct dependencies. Feature lists of wasmtime and wasmtime-wasi 52.0.1 were read from their published manifests. No build was run, so binary size shares are not measured.

## Direct heavy dependencies

Counts are lock packages in the closure of the crate, and those reachable only through it, from `synapse-cli`. Closures overlap, include dev, optional and platform entries, and are not sizes.

| Crate | Closure | Only through it | Used by | Note |
|---|---|---|---|---|
| wasmtime | 183 | 54 | runtime | default features, INF-015 |
| wasmtime-wasi | 223 | 7 | runtime | p2 and p3 defaults |
| reqwest | 146 | 9 | core, protocol, server tests, telemetry | one version, rustls |
| sentry | 124 | 13 | telemetry | only `backtrace` feature |
| tonic | 112 | 5 | link, server | pulls axum on both sides |
| lettre | 103 | 5 | server | minimal features |
| tokio-postgres | 98 | 19 | server | source of duplicate digest crates |
| axum | 79 | 4 | server | `http2` needed for gRPC |
| rusqlite | 69 | 7 | server | `bundled`, compiles C |
| protox | 28 | 8 | link build only | avoids a system `protoc` |
| sysinfo | 25 | 16 | agent | trimmed features |
| image | 17 | 11 | cli, bench | PNG only |

The CLI closure is 423 of 455 packages.

## Good choices

One TLS stack (rustls with ring), no OpenSSL, trimmed features on reqwest, sentry, lettre, sysinfo, futures-util and image, no logging framework overhead.

## Unused

Only `serde` in `client/cli` was confirmed unused (INF-018). Other low-count matches were real uses or generated code (`tonic-prost`).

## Related findings

INF-015 to INF-019 in [findings.md](findings.md). No automated update of dependencies is configured in the tracked files; Trivy reports fixed critical and high advisories only.

## Needs benchmark

`cargo bloat` or size comparison per feature set, `cargo tree -d`, clean build timings.
