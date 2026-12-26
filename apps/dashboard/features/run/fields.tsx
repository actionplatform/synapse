import { FileDrop } from "@/components/ui/file-drop";
import { Field, Input, Textarea } from "@/components/ui/input";

export function CommandFields() {
  return (
    <>
      <Field label="Command">
        <Textarea name="command" rows={4} required className="border border-border bg-input font-mono" placeholder="echo shard $SYNAPSE_SHARD of $SYNAPSE_SHARDS" />
      </Field>

      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-5">
        <Field label="Shards">
          <Input name="shards" type="number" min={1} defaultValue={1} required />
        </Field>
        <Field label="Labels (runs-on)">
          <Input name="runsOn" placeholder="windows, gpu" />
        </Field>
        <Field label="Docker image">
          <Input name="image" placeholder="alpine:3" />
        </Field>
        <Field label="Reserved memory (MB)">
          <Input name="memory" type="number" min={0} defaultValue={0} required />
        </Field>
        <Field label="Timeout (s)">
          <Input name="timeout" type="number" min={1} defaultValue={3600} required />
        </Field>
      </div>
    </>
  );
}

export function ModuleFields() {
  return (
    <>
      <div className="grid gap-4 lg:grid-cols-2">
        <FileDrop name="module" label=".wasm module" hint="Drop the .wasm or click" accept=".wasm" />
        <FileDrop name="inputs" label="Input files" hint="Drop files or click" multiple />
      </div>
      <Field label="Arguments">
        <Input name="args" defaultValue="image-resize /in /out 256" className="font-mono" />
      </Field>

      <div className="grid gap-4 sm:grid-cols-3">
        <Field label="Files per task">
          <Input name="batch" type="number" min={1} defaultValue={4} required />
        </Field>
        <Field label="Memory (MB)">
          <Input name="memory" type="number" min={1} defaultValue={512} required />
        </Field>
        <Field label="Timeout (s)">
          <Input name="timeout" type="number" min={1} defaultValue={300} required />
        </Field>
      </div>
    </>
  );
}
