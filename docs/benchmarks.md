# Speed-up across machines

Does one job finish sooner on two machines than on one, counting the time to move its files? Measured on 2026-12-28 with two Android phones and the hosted server.

**Short answer:** yes for a job that computes, by 1.2 to 2.0 times over the faster phone of each round. No consistent gain for a job that mostly moves files.

## Setup

| Machine | Declared to the cluster | Power |
|---|---|---|
| Phone `2409BRN2CL`, aarch64 | 8 CPUs, 2,048 MB | Battery during the whole measurement |
| Phone `SM-S908E`, aarch64 | 6 CPUs, 2,048 MB | Charging at the start, on battery by the end |

- Both phones reached the server at `server.synapsecloud.dev` over their own network. The link speed was not measured.
- Jobs were sent through the [MCP server](https://github.com/synapseclouddev/synapse-mcp) and pinned with [`runs_on`](scheduling-and-reliability.md#placement): `node:<name>` for one phone, `android` for both.
- A time is what the server recorded from the creation of a job to its end. It includes queueing, transfers and the report of each result.
- The two phones are not two equal machines, so "two against one" has no single answer. Each table compares against each phone.

## Compute job

24 tasks, each a WebAssembly loop of 1,000,000,000 iterations with a 1-byte input and no output file. One task takes about 4 s on `2409BRN2CL` and between 1 and 7 s on `SM-S908E`.

| Round | `2409BRN2CL` alone | `SM-S908E` alone | Both | Over the faster one |
|---|---|---|---|---|
| 1 | 29.6 s | 11.7 s | 9.8 s | 1.19 times |
| 2 | 28.9 s | 13.8 s | 10.8 s | 1.28 times |
| 3 | 29.4 s | 40.9 s | 20.4 s | 1.44 times |
| 4 | 27.7 s | 42.5 s | 13.8 s | 2.01 times |
| Median | 29.1 s | 27.4 s | 12.3 s | 1.36 times |
| Range | 27.7 to 29.6 s | 11.7 to 42.5 s | 9.8 to 20.4 s | 1.19 to 2.01 times |

- `SM-S908E` had two speeds. In rounds 1 and 2 a task took 1.0 to 1.9 s; when it ran alone in rounds 3 and 4, about 6 s. By the end it was on battery and had new [limits](scheduling-and-reliability.md#limits-of-a-node) set by the owner. These runs cannot tell which of the two, or heat, slowed it, so its median mixes both states.
- With both phones fast (rounds 1 and 2), adding the slower one saved 16% and 22% of the time.
- Using the first two rounds, the two rates add up to an ideal of about 9 s for both phones. The measured 9.8 and 10.8 s are close to it.
- Each phone ran 4 tasks at once, not one per core: 2,048 MB declared and a limit of 512 MB per task. 24 tasks therefore ran in waves.
- A task that computed for 4.2 s held its slot for 5.0 s. The difference is the cost of dispatching and reporting it.

## Data-heavy job

A first stage creates 2 MiB of random bytes, which cannot be compressed. A second stage of 16 [shards](workflows.md#fields) downloads that file and uploads a copy of it, moving 64 MiB per run. It is a [workflow](workflows.md#files-between-jobs) of shell commands, because only workflows pass files from one job to another. The times are of the second stage.

| Round | `2409BRN2CL` alone | `SM-S908E` alone | Both | Over the faster one |
|---|---|---|---|---|
| 1 | 20.1 s | 9.6 s | 13.1 s | 0.74 times |
| 2 | 9.9 s | 9.4 s | 6.9 s | 1.36 times |
| 3 | 9.8 s | not run | not run | |
| Median | 9.9 s | 9.5 s | 10.0 s | |

- There is no consistent gain: both phones were slower than one in round 1 and faster in round 2.
- The first stage, which creates the file and uploads it once, took another 1.5 to 2.7 s.
- Only the single-phone column of `2409BRN2CL` has three runs. The third round of the others did not run, because the files of the earlier runs filled the 256 MiB of [storage of the cluster](deployment.md#limits), which keeps them for 24 hours.

## Limits of these results

- Two phones, one place, one afternoon of one server. Nothing here predicts computers on a local network, which have faster links, or a larger cluster.
- The loop uses no memory and no input, so it is the best case for splitting work.
- The data job computes almost nothing, so it is the worst case. A real job is somewhere between the two.
- Battery drain and temperature were not recorded.

## Run it again

The compute task is this module, sent as text to the `jobs_wasm` tool of the MCP server, with 24 small inputs and `batch_size` 1:

```wat
(module
  (import "wasi_snapshot_preview1" "fd_write"
    (func $w (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "_start") (local $i i32) (local $x i32)
    (loop $l
      local.get $x i32.const 1664525 i32.mul local.get $i i32.add local.set $x
      local.get $i i32.const 1 i32.add local.tee $i i32.const 1000000000 i32.lt_u br_if $l)
    i32.const 16 local.get $x i32.store
    i32.const 0 i32.const 16 i32.store
    i32.const 4 i32.const 4 i32.store
    i32.const 1 i32.const 0 i32.const 1 i32.const 8 call $w drop))
```

The data job is this workflow, with `runs-on` set to the machines to measure:

```yaml
jobs:
  gen:
    artifacts: d.bin
    steps:
      - run: head -c 2097152 /dev/urandom > d.bin
  work:
    needs: gen
    files-from: gen
    shards: 16
    artifacts: out.bin
    steps:
      - run: cp needs/gen/1/d.bin out.bin && sha256sum out.bin
```

Related: [Scheduling and reliability](scheduling-and-reliability.md), [Roadmap](roadmap.md).
