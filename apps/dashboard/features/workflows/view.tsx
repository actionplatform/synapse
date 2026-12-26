"use client";

import { Play } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import { PageHeader } from "@/components/layout/page";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/input";
import { Panel, PanelBody, PanelHeader } from "@/components/ui/panel";
import { parseWorkflow, runWorkflow, type StageState } from "@/lib/jobs";

import { Stages } from "./stages";

const STORAGE = "synapse-workflow";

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

export function WorkflowView() {
  const [text, setText] = useState(EXAMPLE);
  const [states, setStates] = useState<Record<string, StageState>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    setText(localStorage.getItem(STORAGE) ?? EXAMPLE);
  }, []);

  const preview = useMemo(() => {
    try {
      return { stages: [...parseWorkflow(text)], invalid: "" };
    } catch (failure) {
      return { stages: [], invalid: (failure as Error).message };
    }
  }, [text]);

  const change = (value: string) => {
    setText(value);
    localStorage.setItem(STORAGE, value);
  };

  const run = async () => {
    setBusy(true);
    setError("");
    setStates({});

    try {
      await runWorkflow(text, setStates);
    } catch (failure) {
      setError((failure as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <PageHeader title="Workflows" description="Stages are coordinated by this page. If you leave it, the remaining ones are not submitted." />

      <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,2fr)_minmax(320px,1fr)]">
        <Panel>
          <PanelHeader
            title="workflow.yml"
            aside={
              <Button loading={busy} disabled={!!preview.invalid} onClick={run}>
                <Play /> Run workflow
              </Button>
            }
          />
          <PanelBody>
            <Textarea
              rows={22}
              aria-label="Workflow"
              className="border border-border bg-input font-mono text-[13px] leading-6"
              spellCheck={false}
              value={text}
              onChange={(event) => change(event.target.value)}
            />

            {(preview.invalid || error) && <p className="mt-2 text-status-bad">{preview.invalid || error}</p>}
          </PanelBody>
        </Panel>

        <Stages stages={preview.stages} states={states} />
      </div>
    </>
  );
}
