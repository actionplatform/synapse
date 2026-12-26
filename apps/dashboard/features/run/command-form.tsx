import { useState } from "react";

import { LazyCodeEditor } from "@/components/ui/lazy-code-editor";
import { list, runCommand } from "@/lib/jobs";

import { Section, TextField } from "./fields";
import { RunForm } from "./form";
import { integer } from "./validate";

export function CommandForm({ hidden }: { hidden: boolean }) {
  const [command, setCommand] = useState("");
  const [runsOn, setRunsOn] = useState("");
  const [image, setImage] = useState("");
  const [shards, setShards] = useState("1");
  const [memory, setMemory] = useState("0");
  const [timeout, setTimeoutSecs] = useState("3600");

  const errors = { shards: integer(shards, 1), memory: integer(memory, 0), timeout: integer(timeout, 1) };
  const invalid = !command.trim() || Object.values(errors).some(Boolean);

  const send = () =>
    runCommand({
      command: command.trim(),
      shards: Number(shards),
      runsOn: list(runsOn),
      image: image.trim(),
      memoryMb: Number(memory),
      timeoutSecs: Number(timeout),
    });

  return (
    <RunForm hidden={hidden} invalid={invalid} send={send}>
      <div className="h-[216px] resize-y overflow-hidden rounded-control border border-border">
        <LazyCodeEditor language="shell" label="Command" placeholder="echo shard $SYNAPSE_SHARD of $SYNAPSE_SHARDS" value={command} onChange={setCommand} />
      </div>

      <Section title="Execution" className="sm:grid-cols-2">
        <TextField label="Labels (runs-on)" placeholder="windows, gpu" value={runsOn} onChange={setRunsOn} />
        <TextField label="Docker image" placeholder="alpine:3" value={image} onChange={setImage} />
      </Section>

      <Section title="Resources" className="sm:grid-cols-3">
        <TextField label="Shards" numeric value={shards} onChange={setShards} error={errors.shards} />
        <TextField label="Reserved memory" numeric unit="MB" value={memory} onChange={setMemory} error={errors.memory} />
        <TextField label="Timeout" numeric unit="s" value={timeout} onChange={setTimeoutSecs} error={errors.timeout} />
      </Section>
    </RunForm>
  );
}
