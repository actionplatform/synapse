# Benchmarks

Only numbers that were read from a machine, a registry or a CI run are here. The audit itself ran no benchmark of the product.

## Speed-up on two phones

Source: pull request #311 (open), which adds `docs/benchmarks.md` with the full method. Measured on 2026-12-28.

- **Environment:** two aarch64 Android phones with 8 and 6 CPUs, 2,048 MB declared on each, and the hosted server. The link speed was not measured.
- **Method:** jobs pinned with `runs_on`, timed by the server from the creation of the job to its end. Four rounds.
- **Compute job:** 24 WebAssembly tasks of 1,000,000,000 loop steps each.

| | Phone A | Phone B | Both | Over the faster one |
|---|---|---|---|---|
| Compute, median | 29.1 s | 27.4 s | 12.3 s | 1.36 times |
| Compute, range | 27.7 to 29.6 s | 11.7 to 42.5 s | 9.8 to 20.4 s | 1.19 to 2.01 times |
| Data, 64 MiB moved, median | 9.9 s | 9.5 s | 10.0 s | No consistent gain |

- A task that computed for 4.2 s held its slot for 5.0 s, so dispatch and report cost about 0.8 s.
- **Limits:** one of the phones changed its speed between rounds, the data job has two or three runs, and nothing here predicts computers on a local network.

## Agent on a development machine

- **Environment:** 12 cores, macOS, 686 processes, load average between 12.8 and 19.5. Times are high because of the load.
- **Method:** the operating system's process counters for an agent that was already running (debug build of an earlier version), and the elapsed time of each helper program.

| Item | Result | Runs |
|---|---|---|
| Idle agent, processor time | 462.7 s in about 47 h (0.27% of one core) | 1 process |
| Idle agent, resident memory and threads | About 4.5 MB, 16 threads | 1 process |
| Idle wake-ups | About 18 per second | 1 process |
| `pmset` | Median 14.2 ms, maximum 19.3 ms | 20 |
| `docker version` | Median 29.0 ms, maximum 93.8 ms | 20 |
| Version of 12 tools, in sequence | About 3.1 s, of which `mvn` 1,825 ms | 1 |
| Old agent folders in the temporary folder | 133 folders, 1,686,652 KB, test runs included | 1 count |

Commands of the same kind:

```bash
ps -o time,etime,rss -p <pid>
time pmset -g batt
time docker version
du -sk "$TMPDIR"/synapse-agent-*
```

## Continuous integration and release

- **Environment:** hosted GitHub runners.
- **Method:** start and end of each job as the GitHub API gives them, without queue time. Two runs for each row unless noted, so the spread is not known.

| Job | Duration |
|---|---|
| Tests | 780 to 787 s; two later runs took 765 and 775 s |
| End to end, Linux | 501 to 581 s, of which build 311 to 403 s |
| End to end, Windows | 933 to 1,179 s, of which build 592 to 792 s |
| Windows shell | 402 to 405 s; four later runs took 401 to 418 s |
| Python SDK, each version | 199 to 211 s; four later jobs took 187 to 256 s |
| Browser worker | 176 and 181 s |
| Lint | 105 to 129 s |
| Docker image on a pull request | 351 to 464 s |
| Slowest release job (macOS x86_64) | 1,008 and 1,141 s |

```bash
gh run list --workflow Tests --status success --limit 10
gh run view <run id> --json jobs \
  -q '.jobs[] | "\(.name) \((.completedAt|fromdate)-(.startedAt|fromdate))s"'
```

## Sizes

| Item | Size | Source |
|---|---|---|
| Server image 0.18.2, compressed | 44.3 MB: base 28.25 MB, binary 16.01 MB | Registry manifest |
| CLI archives | 13.5 to 15.6 MB | Release assets |
| Windows installer | 24.0 MB | Release assets |
| Desktop 0.18.2: AppImage, deb, Windows | 94.0, 17.3 and 11.4 MB | Release assets |
| Actions cache | 10.47 GB in 105 entries | Cache API |

```bash
gh api repos/synapseclouddev/synapse/actions/cache/usage
gh release view <tag> --json assets -q '.assets[] | "\(.name) \(.size)"'
```

## Still to benchmark

None of these has a number. Use a release build on a quiet machine, ten runs, and report the median and the spread. Where the last column says so, the tool does not exist yet.

| Question | Command or method | Findings | Ready |
|---|---|---|---|
| Native against sandbox for one image task | `cargo run --release -p synapse-bench -- run <task.wasm> --native <program> --images 200 --workers 1,2,4` | CLI-032, INF-005 | Yes, one case and one run only (CLI-040) |
| History with 1,000,000 jobs | `cargo test --release -p synapse-core -- --ignored` | SRV-038 | Yes, the ignored test exists |
| Idle server with 0, 50 and 2,000 nodes | `pidstat -p <pid> 60 10` | SRV-004, SRV-010 | Needs simulated nodes |
| Memory of a full server, and time of its start | `docker stats`, then time from `docker start` to the first answer of `GET /` | SRV-005, INF-011 | Yes |
| p50, p95 and p99 of the API with 100 and 2,000 tasks | `oha -z 60s -c 50 -H "authorization: Bearer <token>" <server>/v1/jobs/<id>` | SRV-001, SRV-024 | Yes, on a private server |
| Commit time by delay to PostgreSQL | `tc qdisc add dev <if> root netem delay 1ms`, then a job of 2,000 tasks | SRV-006, SRV-015 | Yes, on Linux |
| Deletes without an index | `EXPLAIN (ANALYZE, BUFFERS)` with 1e3, 1e5 and 1e7 rows | SRV-034 | Yes |
| Time of lock, reaper and journal | Read the metrics | SRV-001, SRV-003, SRV-014 | Needs SRV-032 |
| Idle release agent for 10 minutes | `perf stat -e context-switches -p <pid> sleep 600`, or `powermetrics` on macOS | CLI-006, CLI-007 | Yes |
| Short tasks | 1,000 commands `true`, with threads and handshakes counted | CLI-005 | Yes |
| Many small files | 1,000 files of 10 KB with 50 ms of added delay | CLI-012 | Yes |
| Heartbeat during an upload | 64 MiB at 1 Mbit/s | CLI-015 | Yes, on Linux |
| Preparation of a project | 100 and 5,000 files, cold and warm | CLI-016 | Needs a bench case |
| Memory of a large log | A command that prints 100 MiB, with `/usr/bin/time -v` on the agent | CLI-003 | Yes |
| Size and speed with a release profile | Compare binary size, build time and the bench | INF-005, INF-015 | Yes |
| Restart with 100 agents | Requests in each 100 ms | CLI-013 | Needs simulated nodes |
