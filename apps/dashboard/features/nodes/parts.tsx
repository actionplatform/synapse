import { Laptop } from "lucide-react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { Node } from "@/lib/api";
import { cn } from "@/lib/utils";

import { system } from "./format";

const STATES: Record<string, { tone: "success" | "info" | "warning" | "neutral"; dot: string }> = {
  online: { tone: "success", dot: "bg-status-ok" },
  busy: { tone: "info", dot: "bg-status-run" },
  unknown: { tone: "warning", dot: "bg-status-warn" },
  lost: { tone: "neutral", dot: "bg-muted-foreground" },
};

export function NodeStatusBadge({ state }: { state: string }) {
  const { tone, dot } = STATES[state] ?? STATES.lost;

  return (
    <Badge tone={tone} className="capitalize">
      <span aria-hidden className={cn("size-1.5 rounded-full", dot)} />
      {state}
    </Badge>
  );
}

export function NodeIdentity({ node }: { node: Node }) {
  return (
    <div className="flex min-w-0 items-center gap-3">
      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg border border-border text-secondary">
        <Laptop className="size-[18px]" strokeWidth={1.75} aria-hidden="true" />
      </span>

      <span className="min-w-0">
        <span title={node.name} className="block truncate text-sm font-semibold">
          {node.name}
        </span>
        <span className="block truncate text-[13px] text-secondary">
          {system(node.os)} · {node.arch}
        </span>
      </span>
    </div>
  );
}

export function NodeCapabilities({ node }: { node: Node }) {
  const capabilities = [...new Set([...(node.shell ? ["shell"] : []), ...node.labels])];

  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1.5">
      <span className="mr-2 text-[13px] font-medium text-secondary">Capabilities</span>

      {(capabilities.length ? capabilities : ["wasm only"]).map((capability) => (
        <span key={capability} className="max-w-full truncate rounded-md border border-border bg-background px-2 py-0.5 font-mono text-xs text-secondary">
          {capability}
        </span>
      ))}

      {node.taints?.map((taint) => (
        <span key={`taint ${taint}`} title="Runs only the jobs that tolerate this" className="max-w-full truncate rounded-md border border-status-warn/40 bg-status-warn/10 px-2 py-0.5 font-mono text-xs text-status-warn">
          refuses: {taint}
        </span>
      ))}

      {node.on_battery && <span className="rounded-md border border-border bg-background px-2 py-0.5 text-xs text-secondary">On battery</span>}
    </div>
  );
}

export function NodeActions({ node, onRevoke }: { node: Node; onRevoke: (node: Node) => void }) {
  return (
    <Button size="sm" variant="outline" className="h-7 hover:border-status-bad/40 hover:bg-status-bad/10 hover:text-status-bad" onClick={() => onRevoke(node)}>
      Revoke
    </Button>
  );
}
