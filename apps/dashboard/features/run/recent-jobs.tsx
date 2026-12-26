import { ListChecks } from "lucide-react";
import Link from "next/link";

import { EmptyState } from "@/components/ui/empty-state";
import { Panel, PanelHeader } from "@/components/ui/panel";
import { StatusIcon, type Status } from "@/components/ui/status-icon";
import type { Job } from "@/lib/api";
import { useCluster } from "@/lib/cluster";

const RECENT = 5;

function status(job: Job): Status {
  if (job.running) {
    return "running";
  }

  if (job.pending || job.staging) {
    return "queued";
  }

  return job.failed ? "failed" : "done";
}

export function RecentJobs() {
  const { jobs } = useCluster();

  return (
    <Panel>
      <PanelHeader title="Recent jobs" />

      {!jobs.length && <EmptyState icon={ListChecks} title="No jobs yet" className="py-6" />}

      <ul className="divide-y divide-border-subtle">
        {jobs.slice(0, RECENT).map((job) => (
          <li key={job.job_id}>
            <Link href={`/jobs?job=${encodeURIComponent(job.job_id)}`} className="flex items-center gap-3 px-card py-3 hover:bg-surface-hover">
              <StatusIcon status={status(job)} />
              <span title={job.job_id} className="min-w-0 flex-1 truncate font-mono text-[13px]">
                {job.job_id}
              </span>
              <span className="shrink-0 text-[13px] tabular-nums text-secondary">
                {job.done}/{job.total}
              </span>
            </Link>
          </li>
        ))}
      </ul>
    </Panel>
  );
}
