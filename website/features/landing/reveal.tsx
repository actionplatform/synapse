"use client";

import { type ReactNode, useEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";

export function Reveal({ children, className, delay = 0 }: { children: ReactNode; className?: string; delay?: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const [shown, setShown] = useState(false);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (!("IntersectionObserver" in window)) { setShown(true); return; }
    const io = new IntersectionObserver((entries) => { if (entries.some((e) => e.isIntersecting)) { setShown(true); io.disconnect(); } }, { rootMargin: "0px 0px -10% 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, []);

  return (
    <div ref={ref} style={{ transitionDelay: `${delay}ms` }} className={cn("transition-[opacity,transform] duration-700 ease-out motion-reduce:transition-none", shown ? "translate-y-0 opacity-100" : "translate-y-4 opacity-0 motion-reduce:translate-y-0 motion-reduce:opacity-100", className)}>
      {children}
    </div>
  );
}

const LINES = [
  "$ synapse server --bind 0.0.0.0:7878",
  "$ synapse agent --name desk-pc --concurrency 2",
  "$ synapse submit --module image-resize.wasm --input ./photos --out ./out",
  "→ 32 outputs in 3.3 s across 2 agents, 0 failures",
];

export function Terminal() {
  const [typed, setTyped] = useState(0);
  const [chars, setChars] = useState(0);

  useEffect(() => {
    if (typed >= LINES.length) return;
    const line = LINES[typed];

    if (chars < line.length) {
      const t = setTimeout(() => setChars((c) => c + 1), line.startsWith("→") ? 8 : 18);
      return () => clearTimeout(t);
    }

    const t = setTimeout(() => { setTyped((n) => n + 1); setChars(0); }, 420);
    return () => clearTimeout(t);
  }, [typed, chars]);

  return (
    <pre className="min-h-[9rem] overflow-x-auto p-4 font-mono text-[13px] leading-6 text-secondary md:min-h-[10rem] md:p-6 md:text-sm" aria-label="Terminal session">
      {LINES.slice(0, typed).map((l, i) => <div key={i} className={l.startsWith("→") ? "text-foreground" : undefined}>{l}</div>)}
      {typed < LINES.length && <div className={LINES[typed].startsWith("→") ? "text-foreground" : undefined}>{LINES[typed].slice(0, chars)}<span className="ml-0.5 inline-block h-4 w-2 animate-pulse bg-foreground align-middle" /></div>}
    </pre>
  );
}
