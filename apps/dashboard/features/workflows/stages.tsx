import { Workflow } from "lucide-react";

import { EmptyState } from "@/components/ui/empty-state";
import { Panel, PanelHeader } from "@/components/ui/panel";
import { StatusBadge } from "@/components/ui/status-badge";
import { parseWorkflow, type StageState } from "@/lib/jobs";

type Entries = [string, ReturnType<typeof parseWorkflow> extends Map<string, infer Stage> ? Stage : never][];

export function Stages({ stages, states }: { stages: Entries; states: Record<string, StageState> }) {
  return (
    <Panel>
      <PanelHeader title="Stages" aside={<span className="text-sm text-secondary">{stages.length}</span>} />

      {!stages.length && <EmptyState icon={Workflow} title="Invalid workflow" text="Fix the YAML to see the stages." />}

      <ol className="divide-y divide-border-subtle">
        {stages.map(([name, stage]) => {
          const details = [
            stage.needs.length ? `after ${stage.needs.join(", ")}` : "start",
            stage.shards > 1 ? `${stage.shards} shards` : "",
            stage.image,
            ...stage.runsOn,
          ].filter(Boolean);

          return (
            <li key={name} className="space-y-1.5 px-card py-3">
              <div className="flex items-center justify-between gap-3">
                <span className="min-w-0 truncate font-mono text-sm font-medium">{name}</span>
                <StatusBadge value={states[name] ?? "waiting"} />
              </div>
              <p className="text-[13px] text-secondary">{details.join(" · ")}</p>
              <p className="truncate font-mono text-xs text-muted-foreground">$ {stage.command}</p>
            </li>
          );
        })}
      </ol>
    </Panel>
  );
}
