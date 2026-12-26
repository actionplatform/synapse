"use client";

import { FileCode, Play, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import { PageHeader } from "@/components/layout/page";
import { Button } from "@/components/ui/button";
import { LazyCodeEditor } from "@/components/ui/lazy-code-editor";
import { Panel, PanelHeader } from "@/components/ui/panel";
import { runWorkflow, type StageState } from "@/lib/jobs";

import { WorkflowPipeline } from "./pipeline";
import { check, describe, type Entry } from "./validate";

const STORAGE = "synapse-workflow";
const DEBOUNCE = 350;

const EXAMPLE = `jobs:
  build:
    steps:
      - run: echo build
  test:
    needs: build
    shards: 4
    steps:
      - run: echo test $SYNAPSE_SHARD/$SYNAPSE_SHARDS
`;

interface Run {
  text: string;
  stages: Entry[];
  states: Record<string, StageState>;
  stamp?: number;
}

export function WorkflowView() {
  const [text, setText] = useState<string | null>(null);
  const [parsed, setParsed] = useState(() => ({ text: EXAMPLE, ...check(EXAMPLE) }));
  const [valid, setValid] = useState<Entry[]>(parsed.stages);
  const [run, setRun] = useState<Run | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    setText(localStorage.getItem(STORAGE) ?? EXAMPLE);
  }, []);

  useEffect(() => {
    if (text === null) {
      return;
    }

    const timer = setTimeout(() => {
      const next = { text, ...check(text) };

      setParsed(next);

      if (!next.problem) {
        setValid(next.stages);
      }
    }, DEBOUNCE);

    return () => clearTimeout(timer);
  }, [text]);

  const problem = parsed.problem;
  const current = text !== null && parsed.text === text;
  const executed = run && (busy || run.text === text) ? run : null;
  const none = useMemo(() => ({}), []);

  const change = (value: string) => {
    setText(value);
    setError("");
    localStorage.setItem(STORAGE, value);
  };

  const submit = async () => {
    const submitted = text!;

    setBusy(true);
    setError("");
    setRun({ text: submitted, stages: parsed.stages, states: {} });

    try {
      await runWorkflow(submitted, (states, stamp) => setRun((previous) => previous && { ...previous, states, stamp }));
    } catch (failure) {
      setError((failure as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <PageHeader
        title="Workflows"
        actions={
          <Button loading={busy} disabled={!current || !!problem} onClick={submit}>
            <Play /> Run workflow
          </Button>
        }
      />

      <div className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-4">
        <p className="flex items-start gap-3 rounded-[6px] border border-status-warn/40 bg-status-warn/10 px-4 py-2.5 text-sm text-status-warn">
          <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
          Keep this page open. If you leave, remaining stages won’t be submitted.
        </p>

        {error && (
          <p role="alert" className="rounded-[6px] border border-status-bad/40 bg-status-bad/10 px-4 py-2.5 text-sm text-status-bad">
            {error}
          </p>
        )}

        <WorkflowPipeline stages={executed ? executed.stages : valid} states={executed?.states ?? none} stamp={executed?.stamp} outdated={!executed && !!problem} />

        <Panel>
          <PanelHeader
            title={
              <>
                <FileCode className="size-4 text-secondary" aria-hidden /> workflow.yml
              </>
            }
          />

          <div className="h-[clamp(280px,48vh,720px)] resize-y overflow-hidden">
            {text !== null && <LazyCodeEditor language="yaml" label="Workflow" value={text} onChange={change} errorLine={current ? problem?.line : undefined} />}
          </div>

          {current && problem && (
            <p role="alert" className="border-t border-border-subtle px-card py-2.5 font-mono text-xs text-status-bad">
              {describe(problem)}
            </p>
          )}
        </Panel>
      </div>
    </>
  );
}
