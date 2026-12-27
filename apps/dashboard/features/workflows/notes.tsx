import { CircleSlash, Download, Info } from "lucide-react";
import type { ReactNode } from "react";

import { Panel, PanelHeader } from "@/components/ui/panel";

import type { Note } from "./translate";

function Group({ icon, title, items }: { icon: ReactNode; title: string; items: string[] }) {
  if (!items.length) {
    return null;
  }

  return (
    <section className="border-b border-border-subtle px-card py-3 last:border-b-0">
      <h3 className="flex items-center gap-2 text-sm font-medium [&_svg]:size-4 [&_svg]:shrink-0">
        {icon} {title}
        <span className="tabular-nums text-muted-foreground">{items.length}</span>
      </h3>

      <ul className="mt-2 max-h-56 space-y-1 overflow-auto text-[13px] leading-5 text-secondary">
        {items.map((item) => (
          <li key={item} className="wrap-anywhere">
            {item}
          </li>
        ))}
      </ul>
    </section>
  );
}

interface Props {
  notes: Note[];
  sources: string[];
  accepted: boolean;
  onAccept: (accepted: boolean) => void;
}

export function WorkflowNotes({ notes, sources, accepted, onAccept }: Props) {
  const gaps = notes.filter((note) => note.level === "gap").map((note) => note.message);
  const changes = notes.filter((note) => note.level === "change").map((note) => note.message);

  if (!notes.length && !sources.length) {
    return null;
  }

  return (
    <Panel>
      <PanelHeader title="Before you run" description="What this pipeline does differently on your nodes" />

      <Group icon={<CircleSlash className="text-status-warn" aria-hidden />} title="Not supported, left out" items={gaps} />

      {gaps.length > 0 && (
        <label className="flex items-center gap-2 border-b border-border-subtle bg-status-warn/10 px-card py-3 text-sm text-status-warn last:border-b-0">
          <input type="checkbox" checked={accepted} onChange={(event) => onAccept(event.target.checked)} className="size-4 shrink-0 accent-status-warn" />
          Run without {gaps.length === 1 ? "this item" : `these ${gaps.length} items`}
        </label>
      )}

      <Group icon={<Info className="text-secondary" aria-hidden />} title="Works differently" items={changes} />
      <Group icon={<Download className="text-secondary" aria-hidden />} title="Downloaded and run on your nodes, with the permissions of the agent" items={sources} />
    </Panel>
  );
}
