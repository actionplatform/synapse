import { ListChecks, Monitor } from "lucide-react";
import Link from "next/link";

import { EmptyState } from "@/components/ui/empty-state";
import { Panel, PanelHeader } from "@/components/ui/panel";
import { StatusBadge } from "@/components/ui/status-badge";
import { online } from "@/lib/api";
import { useCluster } from "@/lib/cluster";

export function RunAside() {
  const { nodes, jobs } = useCluster();
  const active = nodes.filter(online);

  return (
    <div className="space-y-4">
      <Panel>
        <PanelHeader title="Available nodes" aside={<span className="text-sm text-secondary">{active.length}</span>} />

        {!active.length && <EmptyState icon={Monitor} title="No node online" />}

        <ul className="divide-y divide-border-subtle">
          {active.map((node) => (
            <li key={node.agent_id} className="flex items-center justify-between gap-3 px-card py-3">
              <div className="min-w-0">
                <p className="truncate font-medium">{node.name}</p>
                <p className="truncate font-mono text-xs text-muted-foreground">
                  {[node.shell ? "shell" : "wasm only", ...node.labels].join(" · ")}
                </p>
              </div>
              <StatusBadge value={node.state} />
            </li>
          ))}
        </ul>
      </Panel>

      <Panel>
        <PanelHeader title="Recent jobs" />

        {!jobs.length && <EmptyState icon={ListChecks} title="No jobs yet" />}

        <ul className="divide-y divide-border-subtle">
          {jobs.slice(0, 5).map((job) => (
            <li key={job.job_id}>
              <Link href={`/jobs?job=${encodeURIComponent(job.job_id)}`} className="flex items-center justify-between gap-3 px-card py-3 hover:bg-surface-hover">
                <span className="min-w-0 truncate font-mono text-xs">{job.job_id}</span>
                <span className={job.failed ? "shrink-0 text-status-bad" : "shrink-0 text-secondary"}>
                  {job.done}/{job.total}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      </Panel>
    </div>
  );
}
