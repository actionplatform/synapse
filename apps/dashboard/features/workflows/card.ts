import type { StageState, WorkflowInfo } from "@/lib/api";

import type { Entry } from "./translate";

export interface Card {
  name: string;
  title: string;
  text: string;
  needs: string[];
  details: string[];
  shards: number;
  finished: number;
  state: StageState;
  reason?: string | null;
  job?: string | null;
}

export const drafted = (stages: Entry[]): Card[] =>
  stages.map(([name, stage]) => ({
    name,
    title: stage.label ?? name,
    text: stage.summary ?? `$ ${stage.command}`,
    needs: stage.needs,
    details: [stage.image, ...stage.runsOn].filter(Boolean),
    shards: stage.shards,
    finished: 0,
    state: "waiting",
  }));

export const started = (workflow: WorkflowInfo): Card[] =>
  workflow.stages.map((stage) => ({
    name: stage.name,
    title: stage.label ?? stage.name,
    text: stage.summary,
    needs: stage.needs,
    details: [stage.image ?? "", ...stage.runs_on].filter(Boolean),
    shards: stage.shards,
    finished: stage.shards_done + stage.shards_failed,
    state: stage.state,
    reason: stage.reason,
    job: stage.job_id,
  }));
