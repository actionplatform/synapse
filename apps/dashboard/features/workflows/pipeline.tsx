"use client";

import { useEffect, useMemo, useRef, useState } from "react";

import { Panel, PanelHeader } from "@/components/ui/panel";
import type { StageState } from "@/lib/jobs";

import { CARD_HEIGHT, layout } from "./graph";
import { WorkflowStage } from "./stage";
import type { Entry } from "./translate";

interface Props {
  stages: Entry[];
  states: Record<string, StageState>;
  stamp?: number;
  outdated: boolean;
}

export function WorkflowPipeline({ stages, states, stamp, outdated }: Props) {
  const viewport = useRef<HTMLDivElement>(null);
  const [available, setAvailable] = useState(0);

  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => setAvailable(entry.contentRect.width));

    observer.observe(viewport.current!);

    return () => observer.disconnect();
  }, []);

  const graph = useMemo(() => layout(stages.map(([name, stage]) => ({ name, needs: stage.needs })), available), [stages, available]);

  return (
    <Panel>
      <PanelHeader
        title="Stages"
        aside={
          <span className="flex items-center gap-3 text-sm text-secondary">
            {outdated && <span className="text-status-warn">Outdated until the file is valid</span>}
            <span className="tabular-nums">{stages.length}</span>
          </span>
        }
      />

      <div className="max-h-[420px] overflow-auto p-4">
        <div ref={viewport} className="min-w-0">
          {!stages.length && <p className="py-6 text-center text-sm text-secondary">Fix the file to see the stages.</p>}

          <div className="relative" style={{ width: graph.width, height: graph.height }}>
            <svg width={graph.width} height={graph.height} className="absolute inset-0 overflow-visible" aria-hidden>
              <defs>
                <marker id="arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto">
                  <path d="M 0 0 L 8 4 L 0 8 z" fill="#71717a" />
                </marker>
              </defs>

              {graph.edges.map((edge) => (
                <path
                  key={`${edge.from}>${edge.to}`}
                  d={edge.path}
                  fill="none"
                  strokeWidth={1.5}
                  markerEnd="url(#arrow)"
                  className={states[edge.from] === "done" ? "stroke-status-ok/60" : "stroke-border-hover"}
                />
              ))}
            </svg>

            <ol>
              {stages.map(([name, stage]) => {
                const state = states[name] ?? "waiting";
                const position = graph.positions.get(name)!;

                return (
                  <WorkflowStage
                    key={name}
                    name={name}
                    stage={stage}
                    state={state}
                    job={stamp && state !== "waiting" && state !== "skipped" ? `wf-${stamp}-${name}` : undefined}
                    x={position.x}
                    y={position.y}
                    width={graph.cardWidth}
                    height={CARD_HEIGHT}
                  />
                );
              })}
            </ol>
          </div>
        </div>
      </div>
    </Panel>
  );
}
