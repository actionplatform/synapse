import type { Node } from "@/lib/api";
import { cn } from "@/lib/utils";

import { ago, gigabytes } from "./format";
import { NodeActions, NodeCapabilities, NodeIdentity, NodeStatusBadge } from "./parts";

const COLUMNS = [
  { label: "Node", width: "auto" },
  { label: "Status", width: 128 },
  { label: "CPU", width: 108 },
  { label: "RAM", width: 92 },
  { label: "Running", width: 92 },
  { label: "Completed", width: 108 },
  { label: "Last seen", width: 112 },
];

const cell = "px-3 py-2.5 align-middle whitespace-nowrap first:pl-5 last:pr-5";

interface Props {
  nodes: Node[];
  onRevoke: (node: Node) => void;
}

function NodeRow({ node, onRevoke }: { node: Node; onRevoke: (node: Node) => void }) {
  return (
    <tbody className="border-t border-border transition-colors hover:bg-surface-hover/60">
      <tr className="h-15">
        <td className={cell}>
          <NodeIdentity node={node} />
        </td>
        <td className={cell}>
          <NodeStatusBadge state={node.state} />
        </td>
        <td className={cn(cell, "tabular-nums")}>{node.cpus} cores</td>
        <td className={cn(cell, "tabular-nums")}>{gigabytes(node.memory_mb)} GB</td>
        <td className={cn(cell, "tabular-nums")}>{node.running}</td>
        <td className={cn(cell, "tabular-nums")}>{node.completed}</td>
        <td className={cn(cell, "text-secondary tabular-nums")}>{ago(node.last_seen_secs)}</td>
      </tr>

      <tr>
        <td colSpan={COLUMNS.length} className="px-5">
          <div className="flex min-h-11 items-center justify-between gap-3 border-t border-border py-1.5">
            <NodeCapabilities node={node} />
            <NodeActions node={node} onRevoke={onRevoke} />
          </div>
        </td>
      </tr>
    </tbody>
  );
}

function NodeCard({ node, onRevoke }: { node: Node; onRevoke: (node: Node) => void }) {
  const values = [
    ["CPU", `${node.cpus} cores`],
    ["RAM", `${gigabytes(node.memory_mb)} GB`],
    ["Running", node.running],
    ["Completed", node.completed],
    ["Last seen", ago(node.last_seen_secs)],
  ];

  return (
    <li className="space-y-3 rounded-lg border border-border bg-surface p-3">
      <div className="flex items-start justify-between gap-3">
        <NodeIdentity node={node} />
        <NodeStatusBadge state={node.state} />
      </div>

      <dl className="grid grid-cols-3 gap-2">
        {values.map(([label, value]) => (
          <div key={label}>
            <dt className="text-[11px] tracking-wide text-secondary uppercase">{label}</dt>
            <dd className="text-sm tabular-nums">{value}</dd>
          </div>
        ))}
      </dl>

      <div className="flex items-end justify-between gap-3 border-t border-border pt-3">
        <NodeCapabilities node={node} />
        <NodeActions node={node} onRevoke={onRevoke} />
      </div>
    </li>
  );
}

export function NodesTable({ nodes, onRevoke }: Props) {
  return (
    <>
      <div className="hidden overflow-x-auto rounded-lg border border-border bg-surface md:block xl:overflow-visible">
        <table className="w-full min-w-[860px] table-fixed border-collapse text-sm">
          <colgroup>
            {COLUMNS.map((column) => (
              <col key={column.label} style={{ width: column.width }} />
            ))}
          </colgroup>

          <thead>
            <tr>
              {COLUMNS.map((column) => (
                <th
                  key={column.label}
                  className="sticky top-0 z-10 h-10 bg-surface px-3 text-left text-[13px] font-medium text-secondary shadow-[inset_0_-1px_0_var(--border)] first:rounded-tl-lg first:pl-5 last:rounded-tr-lg last:pr-5"
                >
                  {column.label}
                </th>
              ))}
            </tr>
          </thead>

          {nodes.map((node) => (
            <NodeRow key={node.agent_id} node={node} onRevoke={onRevoke} />
          ))}
        </table>
      </div>

      <ul className="space-y-3 md:hidden">
        {nodes.map((node) => (
          <NodeCard key={node.agent_id} node={node} onRevoke={onRevoke} />
        ))}
      </ul>
    </>
  );
}
