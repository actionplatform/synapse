import Link from "next/link";
import { memo } from "react";

import { StatusIcon } from "@/components/ui/status-icon";
import { cn } from "@/lib/utils";

import type { Card } from "./card";

interface Props {
  stage: Card;
  x: number;
  y: number;
  width: number;
  height: number;
}

export const WorkflowStage = memo(function WorkflowStage({ stage, x, y, width, height }: Props) {
  const { title, state, job } = stage;

  const details = [
    stage.needs.length ? `After ${stage.needs.join(", ")}` : "Start",
    stage.shards > 1 ? `${stage.finished ? `${stage.finished} of ` : ""}${stage.shards} shards` : "",
    ...stage.details,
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

      <p title={stage.reason ?? stage.text} className={cn("truncate font-mono text-[13px]", stage.reason && state === "failed" ? "text-status-bad" : "text-secondary")}>
        {stage.reason ?? stage.text}
      </p>
    </li>
  );
});
