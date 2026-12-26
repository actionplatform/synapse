export interface Node {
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

export interface NewTask {
  job_id: string;
  module_sha: string;
  args: string[];
  input_names: string[];
  limits: { memory_mb: number; fuel: number; timeout_secs: number };
  command?: string | null;
  runs_on?: string[];
  image?: string | null;
  env?: Record<string, string>;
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

const STORAGE = "synapse-token";

export const token = {
  get: () => localStorage.getItem(STORAGE) ?? "",
  set: (value: string) => localStorage.setItem(STORAGE, value),
  clear: () => localStorage.removeItem(STORAGE),
};

async function request(path: string, init: RequestInit = {}) {
  const response = await fetch(path, { ...init, headers: { ...init.headers, Authorization: "Bearer " + token.get() } });

  if (response.status === 401) {
    throw new Unauthorized("This is not a valid admin token.");
  }

  if (!response.ok) {
    const reason = (await response.text()).trim();

    throw new Error(reason && reason.length < 200 ? reason : `the server answered ${response.status}`);
  }

  return response;
}

const json = <T,>(path: string, init?: RequestInit) => request(path, init).then((response) => response.json() as Promise<T>);

const output = (task: number, name: string) => request(`/v1/tasks/${task}/outputs/${encodeURIComponent(name)}`);

export const api = {
  cluster: () => json<ClusterInfo>("/v1/cluster"),
  nodes: () => json<Node[]>("/v1/nodes"),
  jobs: () => json<Job[]>("/v1/jobs"),
  job: (id: string) => json<Job>(`/v1/jobs/${encodeURIComponent(id)}`),
  revoke: (key: string) => request(`/v1/nodes/${encodeURIComponent(key)}/revoke`, { method: "POST" }),
  putModule: (file: Blob) => json<{ sha: string }>("/v1/modules", { method: "PUT", body: file }),
  createTask: (task: NewTask) =>
    json<{ task_id: number }>("/v1/tasks", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(task),
    }),
  putInput: (task: number, name: string, file: Blob) =>
    request(`/v1/tasks/${task}/inputs/${encodeURIComponent(name)}`, { method: "PUT", body: file }),
  ready: (task: number) => request(`/v1/tasks/${task}/ready`, { method: "POST" }),
  log: (task: number) => request(`/v1/tasks/${task}/log`).then((response) => response.text()),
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

export const finished = (job: Job) => job.done + job.failed === job.total;
