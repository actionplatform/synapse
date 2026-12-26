"use client";

import { Monitor, Plus } from "lucide-react";
import { useState } from "react";

import { PageHeader } from "@/components/layout/page";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/dialog";
import { EmptyState } from "@/components/ui/empty-state";
import { Of, Tile } from "@/components/ui/tile";
import { api, online, type Node } from "@/lib/api";
import { useCluster } from "@/lib/cluster";
import { cn } from "@/lib/utils";

import { AddMachine } from "./add-machine";

const DOTS: Record<string, string> = { online: "bg-status-ok", busy: "bg-status-run", unknown: "bg-status-warn", lost: "bg-status-bad" };

const sum = (nodes: Node[], key: "cpus" | "memory_mb" | "running" | "completed") => nodes.reduce((total, node) => total + node[key], 0);

export function NodesView() {
  const { nodes, refresh } = useCluster();
  const active = nodes.filter(online);

  const [adding, setAdding] = useState(false);
  const [target, setTarget] = useState<Node | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");

  const close = () => {
    setTarget(null);
    setError("");
  };

  const revoke = async (node: Node) => {
    setPending(true);
    setError("");

    try {
      await api.revoke(node.key);
      await refresh();
      close();
    } catch (failure) {
      setError((failure as Error).message);
    } finally {
      setPending(false);
    }
  };

  const add = (
    <Button onClick={() => setAdding(true)}>
      <Plus /> Add a machine
    </Button>
  );

  return (
    <>
      <PageHeader title="Nodes" description="Computers connected to this cluster." actions={nodes.length ? add : undefined} />

      <AddMachine open={adding} onClose={() => setAdding(false)} />

      <section aria-label="Summary" className="mb-section grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-5">
        <Tile label="Active nodes">
          <Of value={active.length} total={nodes.length} />
        </Tile>
        <Tile label="Cores">{sum(active, "cpus")}</Tile>
        <Tile label="RAM">
          {(sum(active, "memory_mb") / 1024).toFixed(0)} <span className="text-sm font-normal text-secondary">GB</span>
        </Tile>
        <Tile label="Running">{sum(nodes, "running")}</Tile>
        <Tile label="Completed">{sum(nodes, "completed")}</Tile>
      </section>

      {!nodes.length && <EmptyState icon={Monitor} title="No machine yet" text="Add a computer to this cluster to start running work." action={add} />}

      <ul className="grid grid-cols-1 gap-4 md:grid-cols-[repeat(auto-fit,minmax(320px,1fr))]">
        {nodes.map((node) => (
          <li key={node.agent_id} className="flex flex-col gap-2 rounded-lg border border-border bg-surface p-4">
            <div className="flex items-start gap-2.5">
              <span aria-hidden className={cn("mt-[7px] size-2 shrink-0 rounded-full", DOTS[node.state] ?? "bg-muted-foreground")} />
              <span className="min-w-0 flex-1 text-sm font-medium">{node.name}</span>
              <span className="text-right text-[13px] text-secondary">
                {node.state} · {node.last_seen_secs}s
              </span>
            </div>

            <p className="text-[13px] text-secondary">
              {node.os} · {node.arch} · {node.cpus} cores · {(node.memory_mb / 1024).toFixed(1)} GB
            </p>

            <p className="font-mono text-xs text-muted-foreground">
              {[node.shell ? "shell" : "", ...node.labels].filter(Boolean).join(" · ") || "wasm only"}
            </p>

            <div className="flex items-center justify-between gap-3">
              <span className="text-[13px] text-secondary">
                running {node.running} · completed {node.completed}
              </span>

              <Button size="sm" variant="destructive" onClick={() => setTarget(node)}>
                Revoke
              </Button>
            </div>
          </li>
        ))}
      </ul>

      <ConfirmDialog
        key={target?.agent_id}
        open={!!target}
        onClose={close}
        onConfirm={() => target && revoke(target)}
        title={`Revoke ${target?.name ?? "node"}?`}
        description="This node's key will not be able to connect again."
        confirmLabel="Revoke"
        pending={pending}
        danger
      >
        {error && <p className="text-sm text-status-bad">{error}</p>}
      </ConfirmDialog>
    </>
  );
}
