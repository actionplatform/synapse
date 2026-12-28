# Infrastructure analysis

Scope: Dockerfile, CI workflows and actions, packaging, root manifests, deployment documents. Findings are in [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

## Measured baseline

| Item | Value | Source |
|---|---|---|
| Image 0.18.2, compressed | 44.3 MB (base 28.25, binary 16.01) | registry manifest |
| CLI archives | 13.5 to 15.6 MB | release assets |
| Windows installer | 24.0 MB | release assets |
| Actions cache | 10.47 GB, 105 entries | cache API |
| tests | 780 to 787 s | two runs |
| e2e Linux / Windows | 501 to 581 s / 933 to 1179 s | two runs |
| Windows shell | 402 to 405 s | two runs |
| lint | 105 to 129 s | two runs |
| Package Docker on pull request | 351 to 464 s | two runs |
| Release downloads, slowest job | 1008 to 1141 s (macOS x86_64) | releases 0.18.1, 0.18.2 |

Samples are small (two runs each) and exclude queue time.

## Summary

- Image: two stages, non-root user, `.dockerignore` as an allow list. No dependency layer (PR #285 adds one), no release profile, amd64 only, no health check.
- CI: no Rust cache and no cancel of superseded runs on master today; PR #285 addresses both and the cache size. PR #299 only makes a stalled Windows installation in e2e fail after 8 minutes with its log; it changes no performance finding.
- No compose file, service unit or install script is in the repository; deployment is described in documents only.
- Graceful shutdown: server partial, agent none.
- Small machines: state is memory resident and default limits assume about 1.3 GB of payload alone.

## Priorities

1. Merge the CI cache work (INF-001, INF-002, INF-003).
2. Agent and server shutdown (INF-009, INF-010).
3. Readiness and health check (INF-008), small-machine profile (INF-011).
4. Release profile with measurements (INF-005).

## Needs benchmark

Resident memory of an idle and loaded server, out-of-memory threshold, effect of LTO, cold start time.
