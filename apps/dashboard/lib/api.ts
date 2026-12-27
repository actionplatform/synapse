import { DESKTOP } from "@/lib/desktop";

export interface Usage {
  cpu_percent: number;
  memory_used_mb: number;
  memory_total_mb: number;
  disk_free_mb: number | null;
  disk_total_mb: number | null;
  slots: number;
}

export interface Sample {
  cpu_percent: number;
  memory_used_mb: number;
}

export interface Node {
  usage?: Usage;
  history?: Sample[];
  agent_id: string;
  name: string;
  os: string;
  arch: string;
  cpus: number;
  memory_mb: number;
  state: string;
  running: number;
  completed: number;
  last_seen_secs: number;
  shell: boolean;
  labels: string[];
  taints?: string[];
  on_battery?: boolean;
  drained?: boolean;
  key: string;
}

export interface Task {
  task_id: number;
  status: string;
  attempts: number;
  agent: string | null;
  elapsed_ms: number | null;
  outcome: string | null;
  outputs: string[];
  log?: boolean;
}

export interface TaskEvent {
  at_ms: number;
  kind: "queued" | "started" | "failed" | "lost" | "released" | "cancelled" | "finished";
  node: string | null;
  detail: string | null;
}

export interface TaskDetail extends Task {
  events: TaskEvent[];
  nodes: { node: string; lacks: string[] }[];
}

export interface Job {
  job_id: string;
  total: number;
  staging: number;
  pending: number;
  running: number;
  done: number;
  failed: number;
  tasks: Task[];
}

export type JobStatus = "running" | "queued" | "done" | "failed";

export interface JobSummary {
  id: string;
  status: JobStatus;
  total: number;
  completed: number;
  running: number;
  failed: number;
  queued: number;
  created_ms: number;
  started_ms: number | null;
  finished_ms: number | null;
}

export interface JobPage {
  items: JobSummary[];
  next_cursor: string | null;
  total: number;
  newer: number;
  now: number;
}

export type JobDetail = JobSummary & { now: number };

export interface TaskPage {
  items: Task[];
  next_cursor: number | null;
}

export interface LogChunk {
  start: number;
  end: number;
  first: number;
  text: string;
}

export interface NewTask {
  job_id: string;
  module_sha: string;
  args: string[];
  input_names: string[];
  limits: { memory_mb: number; fuel: number; timeout_secs: number };
  command?: string | null;
  runs_on?: string[];
  image?: string | null;
  shell?: string;
  env?: Record<string, string>;
  retries?: number;
  cpu_millis?: number;
  avoid?: string[];
  tolerates?: string[];
}

export interface NewStage {
  name: string;
  label?: string;
  summary?: string;
  needs: string[];
  when: "success" | "failure" | "always" | "never";
  optional: boolean;
  groups: string[];
  reports: boolean;
  shards: number;
  command: string;
  runs_on: string[];
  image?: string;
  shell?: string;
  env: Record<string, string>;
  memory_mb: number;
  timeout_secs: number;
  retries?: number;
  cpu_millis?: number;
  avoid?: string[];
  tolerates?: string[];
}

export type StageState = "waiting" | "queued" | "running" | "done" | "failed" | "skipped" | "cancelled";

export interface StageInfo {
  name: string;
  label: string | null;
  summary: string;
  needs: string[];
  runs_on: string[];
  image: string | null;
  shards: number;
  state: StageState;
  reason: string | null;
  job_id: string | null;
  shards_done: number;
  shards_failed: number;
}

export type WorkflowStatus = "running" | "done" | "failed" | "cancelled";

export interface WorkflowSummary {
  id: string;
  status: WorkflowStatus;
  created_ms: number;
  finished_ms: number | null;
  stages: number;
  settled: number;
}

export interface WorkflowInfo {
  id: string;
  status: WorkflowStatus;
  created_ms: number;
  finished_ms: number | null;
  now: number;
  stages: StageInfo[];
}

export interface ClusterInfo {
  id: string;
  join_token: string;
  nodes: number;
  max_nodes: number;
  storage_bytes: number;
  max_storage_bytes: number;
  max_upload_bytes: number;
  retention_secs: number;
}

export class Unauthorized extends Error {}

export class Failed extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.status = status;
  }
}

const STORAGE = "synapse-token";

let held = "";

const memory = {
  get: () => held,
  set: (value: string) => {
    held = value;
  },
  clear: () => {
    held = "";
  },
};

const storage = {
  get: () => localStorage.getItem(STORAGE) ?? "",
  set: (value: string) => localStorage.setItem(STORAGE, value),
  clear: () => localStorage.removeItem(STORAGE),
};

export const token = DESKTOP ? memory : storage;

async function request(path: string, init: RequestInit = {}) {
  const response = await fetch(path, { ...init, headers: { ...init.headers, Authorization: "Bearer " + token.get() } });

  if (response.status === 401) {
    throw new Unauthorized("This is not a valid admin token.");
  }

  if (!response.ok) {
    const reason = (await response.text()).trim();

    throw new Failed(reason && reason.length < 200 ? reason : `the server answered ${response.status}`, response.status);
  }

  return response;
}

const json = <T,>(path: string, init?: RequestInit) => request(path, init).then((response) => response.json() as Promise<T>);

const output = (task: number, name: string) => request(`/v1/tasks/${task}/outputs/${encodeURIComponent(name)}`);

export const api = {
  cluster: () => json<ClusterInfo>("/v1/cluster"),
  nodes: () => json<Node[]>("/v1/nodes"),
  read: <T,>(path: string, signal: AbortSignal) => json<T>(path, { signal }),
  job: (id: string) => json<Job>(`/v1/jobs/${encodeURIComponent(id)}`),
  drain: (key: string, drained: boolean) => request(`/v1/nodes/${encodeURIComponent(key)}/${drained ? "drain" : "resume"}`, { method: "POST" }),
  revoke: (key: string) => request(`/v1/nodes/${encodeURIComponent(key)}/revoke`, { method: "POST" }),
  putModule: (file: Blob) => json<{ sha: string }>("/v1/modules", { method: "PUT", body: file }),
  createTask: (task: NewTask) =>
    json<{ task_id: number }>("/v1/tasks", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(task),
    }),
  createWorkflow: (workflow: { stages: NewStage[] }) =>
    json<{ id: string }>("/v1/workflows", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(workflow),
    }),
  cancelWorkflow: (id: string) => request(`/v1/workflows/${encodeURIComponent(id)}/cancel`, { method: "POST" }),
  putInput: (task: number, name: string, file: Blob) =>
    request(`/v1/tasks/${task}/inputs/${encodeURIComponent(name)}`, { method: "PUT", body: file }),
  ready: (task: number) => request(`/v1/tasks/${task}/ready`, { method: "POST" }),
  log: async (task: number) => (await output(task, "output.log")).text(),
  download: async (task: number, name: string) => {
    const url = URL.createObjectURL(await (await output(task, name)).blob());
    const link = document.createElement("a");

    link.href = url;
    link.download = name;
    link.click();

    URL.revokeObjectURL(url);
  },
};

export const online = (node: Node) => node.state === "online" || node.state === "busy";
export const available = (node: Node) => online(node) && !node.drained;

export const finished = (job: Job) => job.done + job.failed === job.total;
