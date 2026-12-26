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
}

const FUEL = 2 ** 62;

const labels = (command: Command) => (command.image ? [...command.runsOn, "docker"] : command.runsOn);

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
    throw new Error(`${name}: no online agent with --allow-shell matches the labels and memory`);
  }
}

async function queue(jobId: string, command: Command) {
  for (let shard = 1; shard <= command.shards; shard++) {
    const { task_id } = await api.createTask({
      job_id: jobId,
      module_sha: "",
      args: [],
      input_names: [],
      limits: { memory_mb: command.memoryMb, fuel: 0, timeout_secs: command.timeoutSecs },
      command: command.command,
      runs_on: labels(command),
      image: command.image || null,
      env: { SYNAPSE_SHARD: String(shard), SYNAPSE_SHARDS: String(command.shards) },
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

export function parseWorkflow(text: string) {
  const jobs: Record<string, any> = parse(text)?.jobs ?? {};
  const names = Object.keys(jobs);

  if (!names.length) {
    throw new Error("the workflow has no jobs");
  }

  const stages = new Map<string, Stage>();

  for (const name of names) {
    const job = jobs[name] ?? {};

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

export async function runWorkflow(text: string, report: (states: Record<string, StageState>, stamp: number) => void) {
  const stages = parseWorkflow(text);
  const nodes = await api.nodes();

  stages.forEach((stage, name) => assertRunnable(nodes, stage, name));

  const stamp = Date.now();
  const states: Record<string, StageState> = Object.fromEntries([...stages.keys()].map((name) => [name, "waiting"]));
  const pending = () => Object.values(states).some((state) => state === "waiting" || state === "running");

  while (pending()) {
    for (const [name, stage] of stages) {
      if (states[name] !== "waiting") {
        continue;
      }

      if (stage.needs.some((need) => states[need] === "failed" || states[need] === "skipped")) {
        states[name] = "skipped";
      } else if (stage.needs.every((need) => states[need] === "done")) {
        await queue(`wf-${stamp}-${name}`, stage);
        states[name] = "running";
      }
    }

    report({ ...states }, stamp);

    await new Promise((resolve) => setTimeout(resolve, 500));

    for (const name of Object.keys(states).filter((name) => states[name] === "running")) {
      const job = await api.job(`wf-${stamp}-${name}`);

      if (!job.total) {
        throw new Error(`the server lost job ${name}`);
      }

      if (finished(job)) {
        states[name] = job.failed ? "failed" : "done";
      }
    }

    report({ ...states }, stamp);
  }
}
