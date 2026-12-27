import { parse } from "yaml";

import { api, finished, online, type Node } from "@/lib/api";

export interface Command {
  command: string;
  shards: number;
  runsOn: string[];
  image: string;
  memoryMb: number;
  timeoutSecs: number;
}

export interface Module {
  module: File;
  inputs: File[];
  batch: number;
  args: string;
  memoryMb: number;
  timeoutSecs: number;
}

export interface Stage extends Command {
  needs: string[];
  shell?: string;
  when?: "success" | "failure" | "always" | "never";
  optional?: boolean;
  label?: string;
  summary?: string;
  groups?: string[];
  reports?: boolean;
}

const FUEL = 2 ** 62;

const labels = (command: Command & { shell?: string }) => [
  ...new Set([...command.runsOn, ...(command.image ? ["docker"] : []), ...(command.shell === "cmd" ? ["windows"] : [])]),
];

export const list = (text: string) =>
  text
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);

function assertRunnable(nodes: Node[], command: Command, name: string) {
  const fits = nodes.some(
    (node) =>
      node.shell &&
      online(node) &&
      node.memory_mb >= command.memoryMb &&
      labels(command).every((label) => node.labels.includes(label)),
  );

  if (!fits) {
    const wanted = [...labels(command), ...(command.memoryMb ? [`${command.memoryMb} MB of memory`] : [])];

    throw new Error(`${name}: no online agent with --allow-shell ${wanted.length ? `has ${wanted.join(", ")}` : "is connected"}`);
  }
}

const CHUNK = 16_000;

const pack = (text: string) => text.replaceAll("\\", "\x01");

export function split(script: string) {
  if (script.length <= CHUNK) {
    return { command: script, parts: {} };
  }

  const parts: Record<string, string> = {};

  for (let start = 0; start < script.length; start += CHUNK) {
    parts[`SYNAPSE_SCRIPT_${start / CHUNK + 1}`] = pack(script.slice(start, start + CHUNK));
  }

  const names = Object.keys(parts);

  return { command: `sy_script=$(printf %s "${names.map((name) => `$${name}`).join("")}" | tr '\\001' '\\\\'); unset ${names.join(" ")}; eval "$sy_script"`, parts };
}

async function queue(jobId: string, stage: Command & Partial<Stage>, env: Record<string, string> = {}) {
  const { command, parts } = stage.when ? split(stage.command) : { command: stage.command, parts: {} };

  for (let shard = 1; shard <= stage.shards; shard++) {
    const { task_id } = await api.createTask({
      job_id: jobId,
      module_sha: "",
      args: [],
      input_names: [],
      limits: { memory_mb: stage.memoryMb, fuel: 0, timeout_secs: stage.timeoutSecs },
      command,
      runs_on: labels(stage),
      image: stage.image || null,
      ...(stage.shell ? { shell: stage.shell } : {}),
      env: { ...env, ...parts, SYNAPSE_SHARD: String(shard), SYNAPSE_SHARDS: String(stage.shards) },
    });

    await api.ready(task_id);
  }
}

export async function runCommand(command: Command) {
  assertRunnable(await api.nodes(), command, "command");

  const jobId = `run-${Date.now()}`;

  await queue(jobId, command);

  return jobId;
}

export async function runModule({ module, inputs, batch, args, memoryMb, timeoutSecs }: Module) {
  const { sha } = await api.putModule(module);
  const jobId = `job-${Date.now()}`;

  for (let start = 0; start < inputs.length; start += batch) {
    const files = inputs.slice(start, start + batch);

    const { task_id } = await api.createTask({
      job_id: jobId,
      module_sha: sha,
      args: args.split(/\s+/).filter(Boolean),
      input_names: files.map((file) => file.name),
      limits: { memory_mb: memoryMb, fuel: FUEL, timeout_secs: timeoutSecs },
    });

    for (const file of files) {
      await api.putInput(task_id, file.name, file);
    }

    await api.ready(task_id);
  }

  return jobId;
}

const many = (value: unknown): string[] => (value === undefined ? [] : [value].flat().map(String));

function megabytes(value: unknown) {
  if (value === undefined) {
    return 0;
  }

  const match = /^(\d+)\s*([mg]?)$/i.exec(String(value).trim());

  if (!match) {
    throw new Error(`invalid memory "${value}", use 512m or 8g`);
  }

  return Number(match[1]) * (match[2].toLowerCase() === "g" ? 1024 : 1);
}

const JOB_KEYS = ["steps", "needs", "runs-on", "image", "shell", "memory", "shards", "timeout-secs"];

export function parseWorkflow(text: string) {
  const jobs: Record<string, any> = parse(text)?.jobs ?? {};
  const names = Object.keys(jobs);

  if (!names.length) {
    throw new Error("the workflow has no jobs");
  }

  const stages = new Map<string, Stage>();

  for (const name of names) {
    const job = jobs[name] ?? {};

    const extra = Object.keys(job).find((key) => !JOB_KEYS.includes(key));
    const field = (job.steps ?? []).flatMap((step: object) => Object.keys(step ?? {})).find((key: string) => key !== "run");

    if (extra || field) {
      throw new Error(`Stage "${name}" has the unknown key "${extra ?? field}".`);
    }

    if (job.shell !== undefined && job.shell !== "sh" && job.shell !== "cmd") {
      throw new Error(`Stage "${name}" has the unknown shell "${job.shell}".`);
    }

    const command = (job.steps ?? [])
      .flatMap((step: { run?: string }) => String(step.run ?? "").split("\n"))
      .map((line: string) => line.trim())
      .filter(Boolean)
      .join(" && ");

    if (!/^[\w-]+$/.test(name)) {
      throw new Error(`Stage "${name}" has an invalid name.`);
    }

    if (!command) {
      throw new Error(`Stage "${name}" has no steps.`);
    }

    const needs = many(job.needs);
    const unknown = needs.find((need) => !names.includes(need));
    const shards = Number(job.shards ?? 1);

    if (unknown) {
      throw new Error(`Stage "${name}" depends on unknown stage "${unknown}".`);
    }

    if (!Number.isInteger(shards) || shards < 0) {
      throw new Error(`Stage "${name}" has an invalid number of shards.`);
    }

    stages.set(name, {
      command,
      needs,
      shards: Math.max(1, shards),
      runsOn: many(job["runs-on"]),
      image: job.image ?? "",
      shell: job.shell,
      memoryMb: megabytes(job.memory),
      timeoutSecs: Number(job["timeout-secs"] ?? 3600),
    });
  }

  const resolved = new Set<string>();

  while (resolved.size < stages.size) {
    const next = names.filter((name) => !resolved.has(name) && stages.get(name)!.needs.every((need) => resolved.has(need)));

    if (!next.length) {
      throw new Error("the workflow has a dependency cycle");
    }

    next.forEach((name) => resolved.add(name));
  }

  return stages;
}

export type StageState = "waiting" | "running" | "done" | "failed" | "skipped";
export type States = Record<string, StageState>;

const settled = (state: StageState) => state !== "waiting" && state !== "running";

const passed = (name: string, stages: Map<string, Stage>, states: States) =>
  states[name] === "done" || (states[name] === "failed" && !!stages.get(name)!.optional);

export function decide(name: string, stages: Map<string, Stage>, states: States): "run" | "skip" | "wait" {
  const { needs, when = "success" } = stages.get(name)!;

  if (when === "never") {
    return "skip";
  }

  if (!needs.every((need) => settled(states[need]))) {
    return "wait";
  }

  if (when === "always") {
    return "run";
  }

  if (when === "success") {
    return needs.every((need) => passed(need, stages, states)) ? "run" : "skip";
  }

  const seen = new Set<string>();

  const failed = (need: string): boolean => {
    if (seen.has(need)) {
      return false;
    }

    seen.add(need);

    return (states[need] === "failed" && !stages.get(need)!.optional) || stages.get(need)!.needs.some(failed);
  };

  return needs.some(failed) ? "run" : "skip";
}

export function facts(name: string, stages: Map<string, Stage>, states: States) {
  const groups = new Map<string, string[]>();

  for (const [other, stage] of stages) {
    stage.groups?.forEach((group) => groups.set(group, [...(groups.get(group) ?? []), other]));
  }

  const values: Record<string, string> = {
    SYNAPSE_NEEDS: stages.get(name)!.needs.every((need) => passed(need, stages, states)) ? "success" : "failure",
  };

  for (const [group, members] of groups) {
    if (!members.every((member) => settled(states[member]))) {
      continue;
    }

    const failed = members.some((member) => states[member] === "failed" && !stages.get(member)!.optional);

    values[`SYNAPSE_RESULT_${group}`] = failed ? "failure" : members.every((member) => states[member] === "skipped") ? "skipped" : "success";
  }

  return values;
}

export function readReport(log: string, group: string) {
  const outputs: Record<string, string> = {};

  for (const [, name, value] of log.matchAll(/^::synapse-output::(\w+)::([A-Za-z0-9+/=]*)\r?$/gm)) {
    outputs[`SYNAPSE_OUTPUT_${group}_${name}`] = pack(new TextDecoder().decode(Uint8Array.from(atob(value), (letter) => letter.charCodeAt(0))));
  }

  return { outputs, skipped: /^::synapse-skipped::\r?$/m.test(log) };
}

export async function runWorkflow(entries: [string, Stage][], report: (states: States, stamp: number) => void) {
  const stages = new Map(entries);
  const nodes = await api.nodes();

  for (const [name, stage] of stages) {
    if (stage.when !== "never") {
      assertRunnable(nodes, stage, stage.label ?? name);
    }
  }

  const stamp = Date.now();
  const states: States = Object.fromEntries([...stages.keys()].map((name) => [name, "waiting"]));
  const outputs: Record<string, string> = {};
  const pending = () => Object.values(states).some((state) => !settled(state));

  while (pending()) {
    for (const [name, stage] of stages) {
      const next = states[name] === "waiting" ? decide(name, stages, states) : "wait";

      if (next === "skip") {
        states[name] = "skipped";
      } else if (next === "run") {
        await queue(`wf-${stamp}-${name}`, stage, stage.when && { ...facts(name, stages, states), ...outputs, SYNAPSE_RUN: String(stamp) });
        states[name] = "running";
      }
    }

    report({ ...states }, stamp);

    await new Promise((resolve) => setTimeout(resolve, 500));

    for (const name of Object.keys(states).filter((name) => states[name] === "running")) {
      const job = await api.job(`wf-${stamp}-${name}`);
      const { reports, groups } = stages.get(name)!;

      if (!job.total) {
        throw new Error(`the server lost job ${name}`);
      }

      if (!finished(job)) {
        continue;
      }

      const found = reports && groups ? readReport(await api.log(job.tasks[0].task_id), groups.at(-1)!) : null;

      Object.assign(outputs, found?.outputs);
      states[name] = found?.skipped ? "skipped" : job.failed ? "failed" : "done";
    }

    report({ ...states }, stamp);
  }
}
