"use client";

import { ChevronDown, ListChecks } from "lucide-react";
import { useEffect, useState } from "react";

import { PageHeader } from "@/components/layout/page";
import { EmptyState } from "@/components/ui/empty-state";
import { Panel } from "@/components/ui/panel";
import { Table, TBody, Th } from "@/components/ui/table";
import { useCluster } from "@/lib/cluster";
import { cn } from "@/lib/utils";

import { TaskRow } from "./task-row";

const COLUMNS = [
  { width: 12 },
  { width: 20 },
  { width: 24 },
  { width: 16, hideBelow: "sm" as const },
  { width: 12, hideBelow: "md" as const },
  { width: 16 },
];

export function JobsView() {
  const { jobs } = useCluster();
  const [selected, setSelected] = useState<string | null>(null);

  useEffect(() => {
    setSelected(new URLSearchParams(location.search).get("job"));
  }, []);

  return (
    <>
      <PageHeader title="Jobs" description="The ten most recent jobs." />

      {!jobs.length && <EmptyState icon={ListChecks} title="No jobs yet" text="Submit one from Run or the CLI." />}

      <div className="space-y-4">
        {jobs.map((job) => {
          const open = job.job_id === selected;
          const width = (value: number) => ({ width: `${(value / Math.max(job.total, 1)) * 100}%` });

          return (
            <Panel key={job.job_id}>
              <button type="button" className="block w-full px-card py-3 text-left" aria-expanded={open} onClick={() => setSelected(open ? null : job.job_id)}>
                <span className="flex items-center justify-between gap-3">
                  <span className="min-w-0 truncate font-mono text-sm font-medium">{job.job_id}</span>
                  <span className="flex shrink-0 items-center gap-2 text-sm text-secondary">
                    {job.done}/{job.total} done{job.failed ? ` · ${job.failed} failed` : ""}
                    <ChevronDown className={cn("size-4 transition-transform", open && "rotate-180")} />
                  </span>
                </span>

                <span className="mt-2.5 flex h-1.5 overflow-hidden rounded-full bg-border-subtle">
                  <i className="bg-status-ok" style={width(job.done)} />
                  <i className="bg-status-run" style={width(job.running)} />
                  <i className="bg-border-hover" style={width(job.pending + job.staging)} />
                  <i className="bg-status-bad" style={width(job.failed)} />
                </span>
              </button>

              {open && (
                <Table columns={COLUMNS} className="border-t border-border-subtle">
                  <thead>
                    <tr>
                      <Th>Task</Th>
                      <Th>Status</Th>
                      <Th>Node</Th>
                      <Th numeric hideBelow="sm">
                        Time
                      </Th>
                      <Th numeric hideBelow="md">
                        Attempts
                      </Th>
                      <Th aria-label="Actions" />
                    </tr>
                  </thead>
                  <TBody>
                    {job.tasks.map((task) => (
                      <TaskRow key={task.task_id} task={task} />
                    ))}
                  </TBody>
                </Table>
              )}
            </Panel>
          );
        })}
      </div>
    </>
  );
}
