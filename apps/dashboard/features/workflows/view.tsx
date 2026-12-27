"use client";

import { FileCode, FolderOpen, Play, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import { PageHeader } from "@/components/layout/page";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { LazyCodeEditor } from "@/components/ui/lazy-code-editor";
import { Panel, PanelHeader } from "@/components/ui/panel";
import { runWorkflow, type StageState } from "@/lib/jobs";

import { WorkflowNotes } from "./notes";
import { WorkflowPipeline } from "./pipeline";
import { WorkflowSource } from "./source";
import { detect, type Entry, type Format } from "./translate";
import { forget, readGithub } from "./translate/read";
import { check, describe, inspect } from "./validate";

const STORAGE = "synapse-workflow";
const SOURCE_STORAGE = "synapse-workflow-source";
const DEBOUNCE = 350;
const MAX_FILE = 1024 * 1024;

const FORMATS: Record<Format, { name: string; file: string }> = {
  synapse: { name: "Synapse", file: "workflow.yml" },
  github: { name: "GitHub Actions", file: "workflow.yml" },
  jenkins: { name: "Jenkins", file: "Jenkinsfile" },
};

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

interface Draft {
  text: string;
  repository: string;
  ref: string;
  inputs: Record<string, string>;
}

interface Run {
  draft: Draft;
  stages: Entry[];
  states: Record<string, StageState>;
  stamp?: number;
}

const INITIAL: Draft = { text: EXAMPLE, repository: "", ref: "", inputs: {} };

function restore(): Draft {
  const text = localStorage.getItem(STORAGE) ?? EXAMPLE;

  try {
    const { repository = "", ref = "" } = JSON.parse(localStorage.getItem(SOURCE_STORAGE) ?? "{}");

    return { text, repository: String(repository), ref: String(ref), inputs: {} };
  } catch {
    return { ...INITIAL, text };
  }
}

export function WorkflowView() {
  const [draft, setDraft] = useState<Draft | null>(null);
  const [parsed, setParsed] = useState(() => ({ draft: INITIAL, ...check(EXAMPLE) }));
  const [valid, setValid] = useState<Entry[]>(parsed.plan.stages);
  const [run, setRun] = useState<Run | null>(null);
  const [accepted, setAccepted] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const picker = useRef<HTMLInputElement>(null);

  useEffect(() => setDraft(restore()), []);

  useEffect(() => {
    if (!draft) {
      return;
    }

    let stale = false;

    const timer = setTimeout(async () => {
      const next = await inspect(draft.text, { ...draft, read: readGithub });

      if (stale) {
        return;
      }

      setParsed({ draft, ...next });

      if (!next.problem) {
        setValid(next.plan.stages);
      }
    }, DEBOUNCE);

    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [draft]);

  const { problem, plan } = parsed;
  const text = draft?.text;
  const format = useMemo(() => detect(text ?? EXAMPLE), [text]);
  const current = parsed.draft === draft;
  const gaps = plan.notes.filter((note) => note.level === "gap").map((note) => note.message).join("\n");
  const agreed = !gaps || accepted === gaps;
  const executed = run && (busy || run.draft === draft) ? run : null;
  const none = useMemo(() => ({}), []);

  const change = (values: Partial<Draft>) => {
    const next = { ...(draft ?? INITIAL), ...values };

    setDraft(next);
    setError("");
    localStorage.setItem(STORAGE, next.text);
    localStorage.setItem(SOURCE_STORAGE, JSON.stringify({ repository: next.repository, ref: next.ref }));
  };

  const open = async (file: File | undefined) => {
    if (!file) {
      return;
    }

    if (file.size > MAX_FILE) {
      setError(`${file.name} is too large for a pipeline file.`);

      return;
    }

    forget();
    change({ text: await file.text(), inputs: {} });
  };

  const submit = async () => {
    const submitted = draft!;

    setBusy(true);
    setError("");
    setRun({ draft: submitted, stages: plan.stages, states: {} });

    try {
      await runWorkflow(plan.stages, (states, stamp) => setRun((previous) => previous && { ...previous, states, stamp }));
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
          <Button loading={busy} disabled={!current || !!problem || !agreed} onClick={submit}>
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

        {draft && format !== "synapse" && (
          <WorkflowSource
            repository={draft.repository}
            branch={draft.ref}
            parameters={plan.parameters}
            inputs={draft.inputs}
            onRepository={(repository) => change({ repository })}
            onBranch={(ref) => change({ ref })}
            onInput={(name, value) => change({ inputs: { ...draft.inputs, [name]: value } })}
          />
        )}

        <WorkflowPipeline stages={executed ? executed.stages : valid} states={executed?.states ?? none} stamp={executed?.stamp} outdated={!executed && !!problem} />

        {format !== "synapse" && !problem && <WorkflowNotes notes={plan.notes} sources={plan.sources} accepted={agreed} onAccept={(value) => setAccepted(value ? gaps : "")} />}

        <Panel>
          <PanelHeader
            title={
              <>
                <FileCode className="size-4 text-secondary" aria-hidden /> {FORMATS[format].file}
                <Badge>{FORMATS[format].name}</Badge>
              </>
            }
            description="Paste a Synapse workflow, a GitHub Actions workflow or a declarative Jenkinsfile. Scripted Jenkinsfiles are not supported."
            aside={
              <>
                <Button variant="secondary" size="sm" onClick={() => picker.current?.click()}>
                  <FolderOpen /> Open file
                </Button>

                <input
                  ref={picker}
                  type="file"
                  hidden
                  aria-label="Pipeline file"
                  onChange={(event) => {
                    open(event.target.files?.[0]);
                    event.target.value = "";
                  }}
                />
              </>
            }
          />

          <div className="h-[clamp(280px,48vh,720px)] resize-y overflow-hidden">
            {draft && <LazyCodeEditor language="yaml" label="Workflow" value={draft.text} onChange={(value) => change({ text: value })} errorLine={current ? problem?.line : undefined} />}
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
