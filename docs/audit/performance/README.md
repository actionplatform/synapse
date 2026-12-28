# Performance and scalability audit

A read of the whole repository at commit `3cd5854` for performance, scalability and resource use. Issue: #314. The audit changed no source code.

**Result:** no critical finding, 12 of high severity, 123 in total. Overall score 49 of 100, provisional. Start with the [executive summary](executive-summary.md).

## Documents

| Document | What it covers |
|---|---|
| [Executive summary](executive-summary.md) | Conclusion, main findings, scores with criteria and weights |
| [Findings](findings.md) | Every finding with location, evidence, fix, risk and validation |
| [Optimization roadmap](optimization-roadmap.md) | Six phases and the order of work |
| [Validation plan](validation-plan.md) | How to prove that each change helped |
| [Benchmarks](benchmarks.md) | What was measured, and what still has to be |
| [Audit coverage](audit-coverage.md) | Files read, excluded and pending |
| [Architecture](architecture-analysis.md) | Current design, bottlenecks, recommended design |
| [Scalability](scalability-analysis.md) | From 10 to 1,000,000 users, and large data |
| [Resource efficiency](resource-efficiency.md) | From 1 vCPU and 256 MB to 8 vCPU and 8 GB |

| Analysis by area | Side |
|---|---|
| [API](api-analysis.md), [concurrency](concurrency-analysis.md), [database](database-analysis.md), [queue and workers](workers-analysis.md) | Server |
| [CPU](cpu-analysis.md), [memory](memory-analysis.md), [network](network-analysis.md), [disk I/O](io-analysis.md), [cache](cache-analysis.md) | Agent, CLI, SDK, desktop |
| [Infrastructure](infrastructure-analysis.md), [dependencies](dependencies-analysis.md), [frontend](frontend-analysis.md), [observability](observability-analysis.md) | Build, delivery and operation |

## How certain is it

- **Proven by code:** follows from the source.
- **Calculated or estimated:** arithmetic on constants of the source, with the assumption written next to it.
- **Measured:** read from a machine, a registry or a CI run.
- **Unknown, or needs benchmark:** no number exists, and none is given.

Costs described with a growth (such as O(tasks)) say how a cost changes, not how long it takes.
