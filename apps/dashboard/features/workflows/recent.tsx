import { Panel, PanelHeader } from "@/components/ui/panel";
import { StatusIcon } from "@/components/ui/status-icon";
import { started } from "@/features/jobs/format";
import type { WorkflowSummary } from "@/lib/api";
import { cn } from "@/lib/utils";

interface Props {
  workflows: WorkflowSummary[];
  shown: string;
  onShow: (id: string) => void;
}

export function RecentWorkflows({ workflows, shown, onShow }: Props) {
  if (!workflows.length) {
    return null;
  }

  return (
    <Panel>
      <PanelHeader title="Recent runs" description="The server runs them to the end, with or without this page." />

      <ul className="max-h-64 divide-y divide-border-subtle overflow-auto">
        {workflows.map((workflow) => (
          <li key={workflow.id}>
            <button
              type="button"
              aria-pressed={workflow.id === shown}
              onClick={() => onShow(workflow.id)}
              className={cn("flex w-full items-center gap-3 px-card py-3 text-left hover:bg-surface-hover", workflow.id === shown && "bg-surface-selected")}
            >
              <StatusIcon status={workflow.status} />
              <span className="min-w-0 flex-1 truncate font-mono text-[13px]">{workflow.id}</span>
              <span className="shrink-0 text-[13px] text-secondary">{started(workflow.created_ms)}</span>
              <span className="shrink-0 text-[13px] tabular-nums text-secondary">
                {workflow.settled}/{workflow.stages}
              </span>
            </button>
          </li>
        ))}
      </ul>
    </Panel>
  );
}
