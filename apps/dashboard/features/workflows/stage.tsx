import Link from "next/link";
import { memo } from "react";

import { StatusIcon } from "@/components/ui/status-icon";
import type { Stage, StageState } from "@/lib/jobs";
import { cn } from "@/lib/utils";

interface Props {
  name: string;
  stage: Stage;
  state: StageState;
  job?: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

export const WorkflowStage = memo(function WorkflowStage({ name, stage, state, job, x, y, width, height }: Props) {
  const title = stage.label ?? name;

  const details = [
    stage.needs.length ? `After ${stage.needs.join(", ")}` : "Start",
    stage.shards > 1 ? `${stage.shards} shards` : "",
    stage.image,
    ...stage.runsOn,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <li
      className={cn(
        "absolute flex flex-col justify-between rounded-lg border bg-input p-4",
        state === "running" ? "border-status-run/60" : state === "failed" ? "border-status-bad/50" : "border-border",
      )}
      style={{ left: x, top: y, width, height }}
    >
      <div className="flex items-center justify-between gap-3">
        {job ? (
          <Link href={`/jobs?job=${encodeURIComponent(job)}`} title={job} className="min-w-0 truncate font-mono text-sm font-semibold hover:underline">
            {title}
          </Link>
        ) : (
          <span title={title} className="min-w-0 truncate font-mono text-sm font-semibold">
            {title}
          </span>
        )}

        <span className="flex shrink-0 items-center gap-1.5 rounded-full bg-surface-selected px-2.5 py-0.5 text-xs capitalize text-secondary">
          <StatusIcon status={state} className="size-3.5" />
          {state}
        </span>
      </div>

      <p title={details} className="truncate font-mono text-xs text-muted-foreground">
        {details}
      </p>

      <p title={stage.summary ? undefined : stage.command} className="truncate font-mono text-[13px] text-secondary">
        {stage.summary ?? `$ ${stage.command}`}
      </p>
    </li>
  );
});
