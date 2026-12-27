import { Input } from "@/components/ui/input";
import { Panel, PanelBody, PanelHeader } from "@/components/ui/panel";

import type { Parameter } from "./translate";

interface FieldProps {
  field: Parameter;
  value: string;
  onChange: (value: string) => void;
}

function ParameterField({ field, value, onChange }: FieldProps) {
  if (field.type === "boolean") {
    return (
      <label className="flex min-h-control items-center gap-2 self-end text-sm">
        <input type="checkbox" checked={value === "true"} onChange={(event) => onChange(String(event.target.checked))} className="size-4 accent-foreground" />
        <span className="font-mono">{field.name}</span>
      </label>
    );
  }

  return (
    <label className="block min-w-0 text-sm">
      <span className="mb-1 block text-[13px] text-secondary">
        {field.name}
        {field.required && " (required)"}
      </span>

      {field.type === "choice" ? (
        <select value={value} onChange={(event) => onChange(event.target.value)} className="h-control w-full rounded-control bg-input px-3 font-mono text-sm">
          {field.options.map((option) => (
            <option key={option}>{option}</option>
          ))}
        </select>
      ) : (
        <Input value={value} onChange={(event) => onChange(event.target.value)} className="font-mono" />
      )}

      {field.description && <span className="mt-1 block text-xs text-muted-foreground">{field.description}</span>}
    </label>
  );
}

interface Props {
  repository: string;
  branch: string;
  parameters: Parameter[];
  inputs: Record<string, string>;
  onRepository: (value: string) => void;
  onBranch: (value: string) => void;
  onInput: (name: string, value: string) => void;
}

export function WorkflowSource({ repository, branch, parameters, inputs, onRepository, onBranch, onInput }: Props) {
  return (
    <Panel>
      <PanelHeader title="Source" description="The code this pipeline belongs to. Nodes clone it with their own Git access." />

      <PanelBody className="grid gap-x-6 gap-y-3 sm:grid-cols-2">
        <label className="block min-w-0 text-sm">
          <span className="mb-1 block text-[13px] text-secondary">Repository</span>
          <Input value={repository} placeholder="owner/name or a Git URL" spellCheck={false} onChange={(event) => onRepository(event.target.value)} className="font-mono" />
        </label>

        <label className="block min-w-0 text-sm">
          <span className="mb-1 block text-[13px] text-secondary">Branch, tag or commit</span>
          <Input value={branch} placeholder="The default branch" spellCheck={false} onChange={(event) => onBranch(event.target.value)} className="font-mono" />
        </label>

        {parameters.map((field) => (
          <ParameterField key={field.name} field={field} value={inputs[field.name] ?? field.value} onChange={(value) => onInput(field.name, value)} />
        ))}
      </PanelBody>
    </Panel>
  );
}
