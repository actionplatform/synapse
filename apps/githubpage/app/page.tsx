import { ArrowRight } from "lucide-react";
import Link from "next/link";
import type { ReactNode } from "react";
import { AgentsRouter, Cluster, DistributedJob, StepFiles, StepMachines, StepServer } from "@/components/illustrations/scenes";
import { DashboardWindow, Processor, Retries, Sandbox, WasmCube } from "@/components/illustrations/objects";
import { SiteFooter } from "@/components/site-footer";
import { button } from "@/components/ui/button";
import { Downloads, LandingHeader, Motion, Reveal, Terminal } from "@/features/landing";
import { REPO } from "@/lib/docs";
import { releaseAtBuild } from "@/lib/release";
import { cn } from "@/lib/utils";

const STEPS = [
  { n: "01", title: "Start a server", art: <StepServer />, text: "Run synapse server on a machine your agents can reach. Store state in memory or PostgreSQL." },
  { n: "02", title: "Join your machines", art: <StepMachines />, text: "Start an agent on each device with the server address and join token." },
  { n: "03", title: "Submit a job", art: <StepFiles />, text: "Pass a .wasm module and input files to the CLI. The work is split into tasks and the results come back to you." },
];

const FEATURES = [
  { art: <AgentsRouter />, title: "Agents dial out", text: "Agents poll for work behind NAT without opening inbound ports." },
  { art: <WasmCube />, title: "WebAssembly tasks", text: "Run the same .wasm module on x86 and ARM across macOS, Linux and Windows." },
  { art: <Sandbox />, title: "Sandboxed and capped", text: "Wasmtime enforces memory, fuel and time limits for each WebAssembly task." },
  { art: <Retries />, title: "Leases and retries", text: "A lost machine's task returns to the queue and each retry waits longer. Duplicate results are dropped." },
  { art: <DashboardWindow />, title: "HTTP API", text: "Track nodes, jobs and individual tasks from your own tools." },
  { art: <Processor />, title: "One binary", text: "The same executable runs the server, agent and CLI." },
];

function Heading({ eyebrow, title, accent, children }: { eyebrow: string; title: string; accent?: boolean; children?: ReactNode }) {
  return (
    <Reveal>
      <p className={cn("eyebrow", accent && "text-accent")}>{eyebrow}</p>
      <h2 className="section-title mt-5">{title}</h2>
      {children && <p className="mt-4 max-w-[60ch] text-lg text-secondary">{children}</p>}
    </Reveal>
  );
}

export default async function Home() {
  const release = await releaseAtBuild();

  return (
    <div className="min-h-screen">
      <LandingHeader />
      <main>
        <section className="page pb-20 pt-14 md:pb-28 md:pt-20">
          <div className="grid items-center gap-12 lg:grid-cols-[52fr_48fr] lg:gap-8">
            <div>
              <p className="eyebrow">Open source · self-hosted · early spike</p>
              <h1 className="hero-title mt-6">
                <span className="sm:block">Turn idle machines </span>
                <span className="sm:block">into a private </span>
                <span className="sm:block">compute cluster.</span>
              </h1>
              <p className="mt-7 max-w-[50ch] text-lg text-secondary">Connect old laptops, a Raspberry Pi or a home server. Submit jobs from the CLI and follow them over an HTTP API, without Docker or Kubernetes.</p>
              <div className="mt-9 flex flex-col gap-3 sm:flex-row">
                <Link href="/docs/getting-started/" className={button({ size: "xl" })}>Get started <ArrowRight aria-hidden className="arrow size-4" /></Link>
                <a href={REPO} target="_blank" rel="noopener noreferrer" className={button({ variant: "outline", size: "xl" })}>
                  <svg aria-hidden viewBox="0 0 16 16" fill="currentColor" className="size-5"><path d="M8 0a8 8 0 0 0-2.53 15.59c.4.07.55-.17.55-.38v-1.49c-2.23.48-2.7-1.07-2.7-1.07-.36-.93-.89-1.17-.89-1.17-.73-.5.06-.49.06-.49.8.06 1.23.83 1.23.83.71 1.22 1.87.87 2.33.66.07-.52.28-.87.5-1.07-1.78-.2-3.65-.89-3.65-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.6 7.6 0 0 1 4 0c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48v2.2c0 .21.15.46.55.38A8 8 0 0 0 8 0Z" /></svg>
                  View on GitHub
                </a>
              </div>
            </div>
            <Motion className="mx-auto w-full max-w-[640px] lg:max-w-none">
              <Cluster />
            </Motion>
          </div>
          <div className="mt-14 lg:mt-16">
            <Terminal />
          </div>
        </section>

        <section id="how" className="page section scroll-mt-[72px] border-t border-border">
          <Heading eyebrow="How it works" title="Three steps from idle to useful">Agents request work from the server. Your machines need no inbound ports.</Heading>
          <Reveal className="mt-14">
            <Motion>
              <ol className="relative grid overflow-hidden rounded-[10px] border border-border md:grid-cols-3">
                <li aria-hidden className="pointer-events-none absolute left-[16.66%] right-[16.66%] top-[92px] hidden h-0 border-t-2 border-dashed border-accent/50 md:block lg:top-[124px]">
                  <span className="travel absolute -top-[5px] size-2 rounded-full bg-accent" />
                </li>
                {STEPS.map((step, i) => (
                  <li key={step.n} className={cn("relative", i > 0 && "border-t border-border md:border-l md:border-t-0")}>
                    {i > 0 && <span aria-hidden className="absolute -top-5 left-1/2 h-10 border-l-2 border-dashed border-accent/50 md:hidden" />}
                    <div className="step-grid relative flex h-[200px] items-center justify-center px-4 lg:h-[260px]">{step.art}</div>
                    <div className="px-6 pb-8 lg:px-9">
                      <p className="font-mono text-xl text-accent">{step.n}</p>
                      <h3 className="feature-title mt-3">{step.title}</h3>
                      <p className="mt-3 text-base leading-7 text-secondary">{step.text}</p>
                    </div>
                  </li>
                ))}
              </ol>
            </Motion>
          </Reveal>
        </section>

        <section className="page section border-t border-border">
          <Heading eyebrow="What you get" title="Small surface, strict limits" accent />
          <Reveal className="mt-12">
            <Motion>
              <ul className="grid md:grid-cols-2 lg:grid-cols-3">
                {FEATURES.map((feature) => (
                  <li key={feature.title} className="border-border py-9 transition-colors duration-200 hover:bg-surface/60 max-md:[&:not(:first-child)]:border-t md:px-9 md:max-lg:even:border-l md:max-lg:[&:nth-child(n+3)]:border-t lg:[&:not(:nth-child(3n+1))]:border-l lg:[&:nth-child(n+4)]:border-t">
                    {feature.art}
                    <h3 className="feature-title mt-4">{feature.title}</h3>
                    <p className="mt-3 max-w-[36ch] text-base leading-7 text-secondary">{feature.text}</p>
                  </li>
                ))}
              </ul>
            </Motion>
          </Reveal>
        </section>

        <section id="download" className="page section scroll-mt-[72px] border-t border-border">
          <Heading eyebrow="Download" title="One binary for every machine">Each file comes from the latest release.</Heading>
          <div className="mt-10">
            <Downloads initial={release} />
          </div>
        </section>

        <section className="page section border-t border-border">
          <div className="grid items-center gap-12 lg:grid-cols-[44fr_56fr] lg:gap-8">
            <Reveal>
              <p className="eyebrow text-accent">Get started</p>
              <h2 className="cta-title mt-5">
                <span className="sm:block">Run your first job </span>
                <span className="sm:block">in minutes.</span>
              </h2>
              <p className="mt-6 max-w-[46ch] text-lg text-secondary">Start a server, connect two agents and resize a folder of images across both machines.</p>
              <div className="mt-9 flex flex-col gap-3 sm:flex-row">
                <Link href="/docs/getting-started/" className={button({ size: "xl" })}>Read the guide <ArrowRight aria-hidden className="arrow size-4" /></Link>
                <Link href="/docs/architecture/" className={button({ variant: "outline", size: "xl" })}>Architecture</Link>
              </div>
            </Reveal>
            <Motion className="mx-auto w-full max-w-[720px] lg:max-w-none">
              <DistributedJob />
            </Motion>
          </div>
        </section>
      </main>
      <SiteFooter />
    </div>
  );
}
