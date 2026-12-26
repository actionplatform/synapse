import { ArrowRight, Box, Cpu, Gauge, Lock, Network, RefreshCw } from "lucide-react";
import Link from "next/link";
import type { ReactNode } from "react";
import { SiteFooter } from "@/components/site-footer";
import { Button } from "@/components/ui/button";
import { LandingHeader, Reveal, TerminalDemo } from "@/features/landing";

const FEATURES = [
  { icon: Network, title: "Agents dial out", text: "Machines behind NAT or a home router join the cluster with no open inbound port. Agents long-poll the server for work." },
  { icon: Box, title: "WebAssembly tasks", text: "One task.wasm runs on x86, ARM, macOS, Linux and Windows. No per-OS builds and no container images." },
  { icon: Lock, title: "Sandboxed and capped", text: "Memory, fuel and wall-clock limits are enforced by Wasmtime. A task only sees the two folders you hand it." },
  { icon: RefreshCw, title: "Leases and retries", text: "A machine that drops off for a moment keeps its task. A lost one returns it to the queue, and each retry waits longer. Duplicates are dropped." },
  { icon: Gauge, title: "Built-in dashboard", text: "Nodes, jobs and per-task progress in one page served by the server itself. Nothing else to install." },
  { icon: Cpu, title: "One binary", text: "A single synapse executable is the server, the agent and the CLI. Cross-compiles to Windows." },
];

const STEPS = [
  { n: "01", title: "Start a server", text: "Run synapse server on any machine your others can reach. State lives in memory, or in PostgreSQL if you set DATABASE_URL." },
  { n: "02", title: "Join your machines", text: "Run synapse agent on each laptop, desktop or Pi with the server address and the join token of your cluster. Agents pull work when they have capacity." },
  { n: "03", title: "Submit a job", text: "Hand the CLI a .wasm module and input files. The server splits it into tasks and collects the outputs." },
];

const container = "mx-auto w-full max-w-[1400px] px-5 md:px-8";

function Heading({ kicker, title, children }: { kicker: string; title: string; children?: ReactNode }) {
  return (
    <Reveal>
      <div className="font-mono text-[11px] uppercase tracking-[0.18em] text-muted-foreground">{kicker}</div>
      <h2 className="mt-3 max-w-[24ch] text-[28px] font-semibold leading-tight tracking-tight md:text-4xl">{title}</h2>
      {children && <p className="mt-3 max-w-[60ch] text-secondary">{children}</p>}
    </Reveal>
  );
}

export default function Home() {
  return (
    <div className="min-h-screen">
      <LandingHeader />
      <main>
        <section className={`${container} pb-16 pt-16 md:pb-24 md:pt-28`}>
          <Reveal>
            <div className="font-mono text-[11px] uppercase tracking-[0.18em] text-muted-foreground">Open source · self-hosted · early spike</div>
            <h1 className="mt-4 max-w-[18ch] text-4xl font-semibold leading-[1.05] tracking-tight md:text-6xl">Turn every idle machine into one private compute cluster.</h1>
            <p className="mt-5 max-w-[58ch] text-base text-secondary md:text-lg">Old laptops, a Raspberry Pi, a home server, a Windows desktop. One binary, one dashboard, no Docker, no Kubernetes.</p>
            <div className="mt-8 flex flex-wrap gap-3">
              <Link href="/docs/getting-started/"><Button size="lg">Get started <ArrowRight className="size-4" strokeWidth={1.75} /></Button></Link>
              <a href="https://github.com/actionplatform/synapse" target="_blank" rel="noopener noreferrer"><Button size="lg" variant="outline">View on GitHub</Button></a>
            </div>
          </Reveal>
          <Reveal delay={150} className="mt-12 overflow-hidden rounded-lg border border-border bg-surface">
            <div className="flex h-9 items-center gap-1.5 border-b border-border px-4" aria-hidden>
              <span className="size-2.5 rounded-full bg-border-hover" /><span className="size-2.5 rounded-full bg-border-hover" /><span className="size-2.5 rounded-full bg-border-hover" />
            </div>
            <TerminalDemo />
          </Reveal>
        </section>

        <section id="how" className={`${container} scroll-mt-20 border-t border-border py-16 md:py-24`}>
          <Heading kicker="How it works" title="Three steps from idle to useful">Synapse is pull-based. Nothing connects in to your machines.</Heading>
          <div className="mt-10 grid gap-4 md:grid-cols-3">
            {STEPS.map((s, i) => (
              <Reveal key={s.n} delay={i * 80}>
                <div className="h-full rounded-lg border border-border bg-surface p-5">
                  <div className="font-mono text-xs text-muted-foreground">{s.n}</div>
                  <h3 className="mt-3 text-base font-semibold">{s.title}</h3>
                  <p className="mt-2 text-sm text-secondary">{s.text}</p>
                </div>
              </Reveal>
            ))}
          </div>
        </section>

        <section className={`${container} border-t border-border py-16 md:py-24`}>
          <Heading kicker="What you get" title="Small surface, strict limits" />
          <div className="mt-10 grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            {FEATURES.map((f, i) => (
              <Reveal key={f.title} delay={(i % 3) * 80}>
                <div className="h-full rounded-lg border border-border bg-surface p-5">
                  <f.icon className="size-5 text-secondary" strokeWidth={1.75} />
                  <h3 className="mt-4 text-base font-semibold">{f.title}</h3>
                  <p className="mt-2 text-sm text-secondary">{f.text}</p>
                </div>
              </Reveal>
            ))}
          </div>
        </section>

        <section className={`${container} border-t border-border py-16 md:py-24`}>
          <Reveal>
            <h2 className="max-w-[24ch] text-[28px] font-semibold leading-tight tracking-tight md:text-4xl">Run your first job in minutes.</h2>
            <p className="mt-3 max-w-[60ch] text-secondary">Build, start a server and two agents, and resize a folder of images across them.</p>
            <div className="mt-6 flex flex-wrap gap-3">
              <Link href="/docs/getting-started/"><Button size="lg">Read the guide</Button></Link>
              <Link href="/docs/architecture/"><Button size="lg" variant="outline">Architecture</Button></Link>
            </div>
          </Reveal>
        </section>
      </main>
      <SiteFooter />
    </div>
  );
}
