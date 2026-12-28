# Research

Systems studied before writing Synapse, and what each one contributed. Only concepts were taken; no code was copied.

| Project | Studied for | Taken |
|---|---|---|
| BOINC | Volunteer computing at scale | Work units, redundancy, deadline-based reassignment |
| Golem | Decentralised compute market | Provider and requestor roles; warning on GPL licensing |
| Bacalhau | Compute over data | Job spec shape, pull-based nodes |
| Nomad | General scheduler | Lease and allocation lifecycle; warning on BSL licensing |
| Wasmtime | WASM engine | Default runtime: fuel, epochs, store limits |
| Wasmi | WASM interpreter | Candidate runtime for constrained devices |
| WasmEdge | WASM engine | Alternative runtime, compared on features |
| WASI | System interface | `wasm32-wasip1` task contract |
| Ray and Dask | Distributed Python | Task graph and future-style SDK ideas |
| Nebulark | Browser and WASM compute | Reference for opportunistic nodes |
| GitHub Actions runner, Buildkite | Self-hosted agents | Outbound long-poll agents, registration flow |
| Temporal | Durable workflows | Retry and timeout taxonomy |

## Findings that shaped the design

- **Pull beats push** for machines you do not control. Every agent-based system studied that targets arbitrary hosts dials out.
- **Redundancy is a policy**, not a protocol feature. BOINC replicates every task to catch bad results; a private cluster of trusted machines can run each task once and keep replication optional. The [reputation](scheduling-and-reliability.md#reputation-and-spot-checks) of a node per module version, and checks that become rarer as it grows, follow the same idea.
- **Licences matter early.** Golem is GPL and Nomad is BSL, so they were used as references only. Wasmtime, Wasmi and WasmEdge are Apache-2.0.
- **WASM removes the packaging problem.** One artefact runs on every operating system and CPU, which is the main obstacle for heterogeneous idle machines.
- **Android is the hard edge.** Wasmtime lists it as Tier 3. It works on an emulator without signal handlers, and Wasmi stays the fallback.
- **Single-core tasks.** WASI preview1 has no threads. Parallelism comes from running many tasks, not from threads inside one.

## What was not verified

The [speed-up](benchmarks.md) was measured on two physical phones only. Throughput on separate computers, behaviour on iOS and long-running stability have not been measured. See the [roadmap](roadmap.md).

Related: [Design decisions](decisions.md), [Architecture](architecture.md).
