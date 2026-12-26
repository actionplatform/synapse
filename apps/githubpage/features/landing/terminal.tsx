"use client";

import { Check, Copy } from "lucide-react";
import { useState } from "react";

const COMMANDS = [
  "synapse token",
  "synapse server --bind 0.0.0.0:7878",
  "synapse agent --token $JOIN --name desk-pc --concurrency 2",
  "synapse submit --token $ADMIN --module image-resize.wasm --input ./photos --out ./out",
];

const RESULT = "8/8 done, 0 running, 0 failed · 32 files in ./out";

export function Terminal() {
  const [status, setStatus] = useState<"idle" | "copied" | "failed">("idle");

  async function copy() {
    try {
      await navigator.clipboard.writeText(COMMANDS.join("\n"));
      setStatus("copied");
    } catch {
      setStatus("failed");
    }

    setTimeout(() => setStatus("idle"), 2000);
  }

  return (
    <div className="overflow-hidden rounded-[10px] border border-border bg-surface">
      <div className="flex h-12 items-center gap-2 border-b border-border px-4">
        {[0, 1, 2].map((i) => <span key={i} aria-hidden className="size-3 rounded-full bg-border-strong" />)}
        <span role="status" className="ml-auto text-xs text-accent">{status === "copied" ? "Copied" : status === "failed" ? "Copy failed" : ""}</span>
        <button type="button" onClick={copy} aria-label="Copy commands" className="flex size-9 items-center justify-center rounded-md text-secondary transition-colors duration-200 hover:bg-surface-hover hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-foreground">
          {status === "copied" ? <Check className="size-4 text-accent" /> : <Copy className="size-4" />}
        </button>
      </div>
      <pre tabIndex={0} aria-label="Example terminal session" className="overflow-x-auto p-5 font-mono text-sm leading-8 text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-foreground md:p-6 md:text-[15px]">
        <code className="block w-max">
          {COMMANDS.map((command, i) => (
            <span key={command} className="term-line block" style={{ animationDelay: `${i * 250}ms` }}>
              <span className="select-none text-muted-foreground">$ </span>{command}
            </span>
          ))}
          <span className="term-line block font-semibold text-accent" style={{ animationDelay: `${COMMANDS.length * 250 + 200}ms` }}>→ {RESULT}</span>
        </code>
      </pre>
    </div>
  );
}
