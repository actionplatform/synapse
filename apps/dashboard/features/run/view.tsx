"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { PageHeader } from "@/components/layout/page";
import { Button } from "@/components/ui/button";
import { Panel, PanelBody } from "@/components/ui/panel";
import { SegmentedControl } from "@/components/ui/segmented";
import { useCluster } from "@/lib/cluster";
import { list, runCommand, runModule } from "@/lib/jobs";

import { RunAside } from "./aside";
import { CommandFields, ModuleFields } from "./fields";

type Mode = "command" | "wasm";

const MODES: { id: Mode; label: string }[] = [
  { id: "command", label: "Command" },
  { id: "wasm", label: "WASM module" },
];

async function send(mode: Mode, form: FormData) {
  const text = (name: string) => String(form.get(name) ?? "").trim();
  const number = (name: string) => Number(form.get(name) ?? 0);
  const limits = { memoryMb: number("memory"), timeoutSecs: number("timeout") };

  if (mode === "command") {
    return runCommand({
      ...limits,
      command: text("command"),
      shards: number("shards"),
      runsOn: list(text("runsOn")),
      image: text("image"),
    });
  }

  return runModule({
    ...limits,
    module: form.get("module") as File,
    inputs: form.getAll("inputs") as File[],
    batch: number("batch"),
    args: text("args"),
  });
}

export function RunView() {
  const router = useRouter();
  const { refresh } = useCluster();
  const [mode, setMode] = useState<Mode>("command");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();

    const form = new FormData(event.currentTarget);

    setBusy(true);
    setError("");

    try {
      const jobId = await send(mode, form);

      await refresh();
      router.push(`/jobs?job=${encodeURIComponent(jobId)}`);
    } catch (failure) {
      setError((failure as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <PageHeader title="Run" description="Send a command or a WASM module to the cluster." />

      <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,2fr)_minmax(320px,1fr)]">
        <div className="grid gap-4">
        <SegmentedControl label="Type" value={mode} options={MODES} onChange={setMode} />

        <Panel>
          <PanelBody>
          <form className="grid gap-4" onSubmit={submit} key={mode}>
            {mode === "command" ? <CommandFields /> : <ModuleFields />}

            <Button type="submit" loading={busy}>
              Run
            </Button>

            {error && <p className="text-status-bad">{error}</p>}
          </form>
          </PanelBody>
        </Panel>
        </div>

        <RunAside />
      </div>
    </>
  );
}
