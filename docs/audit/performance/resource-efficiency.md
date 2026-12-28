# Resource efficiency

Commit read: `3cd5854`. **No machine size in this document was tested.** The profiles are estimates from the limits in the code.

## Idle consumption

| Part | Value | Standing |
|---|---|---|
| Agent, processor | 462.7 s in about 47 h, about 0.27% of one core | Measured: debug build of an earlier version, macOS |
| Agent, resident memory | About 4.5 MB, 16 threads | Measured on the same process. The system may have moved pages out |
| Agent, timers | About 121 per second in the code, about 18 idle wake-ups per second counted by the system | Proven by code, measured |
| Agent, requests | 17,280 usage reports and 8,640 gRPC pings per day | Calculated |
| Agent, helper programs | 17,280 `pmset` (macOS) and 5,760 `docker version` per day | Calculated |
| Server, processor | One pass over all tasks each second, and one claim per second for each idle slot | Proven by code, cost unknown |
| Server, resident memory | Unknown | Needs benchmark |
| Desktop app | Unknown | Needs benchmark |
| Server image | 44.3 MB compressed | Measured, version 0.18.2 |

## Server memory

```text
memory = process + stored files (--max-total-mb) + uploads in flight (--max-inflight-mb) + tasks and history
```

With the defaults the two payload terms alone are 1,024 + 256 = 1,280 MB. The process and the tasks were not measured. A start reads the stored files from the database into memory, and its peak was not measured either.

## Server profiles

The last column is a starting point to test, not a tested configuration. Half of the uploads in flight is the most that one cluster may use, so `--max-inflight-mb` should be at least twice `--max-upload-mb`.

| Machine | Default limits | Starting point to test |
|---|---|---|
| 1 vCPU, 256 MB | Do not fit: the payload alone may reach five times the memory | `--max-total-mb 64 --max-inflight-mb 32 --max-upload-mb 16 --max-total-tasks 2000`, SQLite |
| 1 vCPU, 512 MB | Do not fit | `--max-total-mb 192 --max-inflight-mb 64 --max-upload-mb 32 --max-total-tasks 5000`, SQLite |
| 1 vCPU, 1 GB | Do not fit when the storage is full | `--max-total-mb 448 --max-inflight-mb 128 --max-total-tasks 10000` |
| 2 vCPU, 2 GB | Payload fits, with about 0.7 GB for the rest | Defaults, database on another machine |
| 2 vCPU, 4 GB | Fit | Defaults |
| 4 vCPU, 8 GB | Fit | `--max-total-mb 4096`; the second pair of cores helps signatures and hashes, not changes of state |
| 8 vCPU, 8 GB | Fit | As above. More cores are not expected to raise the rate of state changes (SRV-001) |

`--max-cluster-mb` is 256 by default. Lower it where the total is lower. Set a memory limit on the container or the service, so that a wrong guess stops one process and not the machine (INF-011).

## Agent profiles

`synapse submit` gives a WebAssembly task 512 MB by default, and the agent opens one slot for each core.

| Machine | What fits | Standing |
|---|---|---|
| 256 MB | Only tasks that ask for less memory | Estimated |
| 1 GB, 1 core | One default task | Estimated |
| 2 GB declared, 6 or 8 cores | Four default tasks at once | Measured on two phones, #311 |
| 8 GB, 8 cores | All eight slots need 4 GB for default tasks | Estimated |

Commands and containers have no reservation when the job names none, so they can fill a machine (issue #295, CLI-026). The log of a command has no limit (CLI-003).

## Minimum requirements

| Role | Minimum | Standing |
|---|---|---|
| Server with default limits | 2 GB of memory | Estimated from the payload limits |
| Server with lower limits | Unknown. 512 MB is the first size to test | Needs benchmark |
| Agent, idle | Tens of MB | Judgement; the measured 4.5 MB comes from one debug process |
| Agent, disk | Up to 2 GiB for projects, 20 GiB for dependencies of each cluster, and the task folders | Proven by code (CLI-018) |
| Processor type | Server image: amd64 only. CLI: amd64 and arm64 | Proven by code (INF-006) |

## What reduces consumption

| Change | Effect | Finding |
|---|---|---|
| Wait for events instead of sleeping | Fewer wake-ups on battery | CLI-006, SRV-010 |
| Read battery and Docker less often | Fewer processes | CLI-007 |
| Report usage when it changes | Fewer requests | CLI-027 |
| Files on demand | Memory follows the work, not the history | SRV-005 |
| A documented profile for small machines | A safe start | INF-011 |
| Wasmtime with the needed features only, release profile | Smaller binary, size unknown | INF-005, INF-015 |

## How to test a profile

```bash
docker run -d --name synapse-small --cpus 1 --memory 512m --memory-swap 512m \
  -e SYNAPSE_MAX_TOTAL_MB=192 -e SYNAPSE_MAX_INFLIGHT_MB=64 -e SYNAPSE_MAX_UPLOAD_MB=32 \
  -e SYNAPSE_MAX_CLUSTER_MB=192 \
  -e SYNAPSE_STATE=/home/synapse/.synapse/synapse.db -v synapse-small:/home/synapse/.synapse \
  -p 7878:7878 <server image>
docker stats --no-stream synapse-small
docker inspect -f '{{.State.OOMKilled}}' synapse-small
```

Fill the storage to its limit, restart the container, and read the memory again. A profile passes when nothing is killed at 100% of its limits.
