# Cache analysis: client side

Scope: programs that run on user machines (agent, CLI, runtime, desktop, link, protocol, telemetry, Python SDK). Full findings with code, fix and validation: [findings.md](findings.md).

> Pull requests that this page calls open may have been merged since. The current state of each finding is in [findings.md](findings.md).

Evidence words: **proven by code**, **calculated** from constants in the source, **measured** on one busy development machine, **needs a benchmark**.

## Findings

| Id | Severity | Finding | Now | After |
|---|---|---|---|---|
| CLI-017 | P2 | The project cache is deleted at each restart | O(project bytes) download after each restart | O(changed files) |
| CLI-018 | P2 | Dependency caches have a limit per cluster, but no check of free disk | Disk O(20 GiB x clusters ever joined); O(all cached files) metadata reads per trim | Disk O(one limit for the machine); O(caches) per trim |
| CLI-022 | P2 | The SDK sends the module again for every submit | O(calls x module bytes) | O(module bytes) once per cluster object |
| CLI-031 | P3 | The module cache counts modules, not bytes, and nothing is kept on disk | Memory O(16 x largest module); compile O(module) after each restart | Memory O(byte limit); O(load) after a restart |
| CLI-033 | P3 | Tasks that start together download the same project files | O(slots x project bytes) | O(project bytes) |
| CLI-036 | P3 | The CLI always uploads the module | O(module) per submit | O(1) when it is known |
| CLI-038 | P3 | The gateway turns off caching for the assets of the dashboard | O(all assets) per load | O(changed assets) |
| CLI-049 | P4 | The examples do not use the dependency cache | O(dependencies) per run | O(changes) |

## Caches on the client

| Cache | Key | Limit | Eviction | Lives after a restart |
|---|---|---|---|---|
| Compiled modules | hash of the module | 16 modules | least recently used | no |
| Project files | hash of the file | 2 GiB | least recently used | no (CLI-017) |
| Dependencies | name given by the workflow | 20 GiB per cluster id | least recently used, hourly | yes |
| Results in the SDK | hash of module, arguments and inputs | 1,024 futures | least recently used | no |
| HTTP connections | host | default of reqwest, 90 s idle | time | no |
| Assets in the desktop | none (`no-store`) | - | - | - |
| Tools of the node | none, all asked each 600 s | - | - | no |

## Correctness

- Modules and project files are found by their hash, so they need no invalidation. This is right.
- Several tasks can have one dependency cache open, and a trim leaves out the caches in use. Containers and plain commands never share one.
- The SDK drops a failed result and asks again. This is right.

## Values that are asked again without need

| Value | Asked | Better |
|---|---|---|
| `max_upload_bytes` | each `submit` with `check` in the SDK | once per cluster object |
| Module in the store | never asked; always sent by SDK and CLI | remember the hash, or ask with `HEAD` |
| Version of each tool | each 600 s | when the file of the tool changes |
| State of the battery | each 5 s | each 60 s |

## Open pull requests

- #283 adds a single flight to the module cache (CLI-025). It should also look at a limit in bytes (CLI-031).
- #301 makes the path of the dependency cache shorter. The limit per cluster and the missing check of free disk stay open (CLI-018, issue #308).

## Order of work

1. Merge #283.
2. Move the project cache beside the dependency cache (CLI-017).
3. One disk limit for the machine, tied to the free space (CLI-018).
4. Remember sent modules in the SDK (CLI-022), then in the CLI (CLI-036).
5. A single flight for project files (CLI-033).

## Benchmarks that are missing

- Compile time against load time from a cache on disk.
- Hit rate of each cache in real clusters. No counter exists today, so a hit rate cannot be given.
