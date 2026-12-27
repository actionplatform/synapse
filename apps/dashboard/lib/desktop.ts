export const DESKTOP = process.env.NEXT_PUBLIC_DESKTOP === "1";

export interface Machine {
  mode: "server" | "agent" | null;
  addresses: string[];
  shared: boolean;
  token: string | null;
  error: string;
  agent: { joined: boolean; running: number; completed: number; failed: number; message: string } | null;
}

declare global {
  interface Window {
    __SYNAPSE_DESKTOP__?: string;
  }
}

async function call(path: string, body?: object): Promise<Machine> {
  const response = await fetch(`/desktop/${path}`, {
    method: body ? "POST" : "GET",
    headers: { "Content-Type": "application/json", "X-Synapse-Desktop": window.__SYNAPSE_DESKTOP__ ?? "" },
    body: body && JSON.stringify(body),
  });

  const answer = await response.json();

  if (!response.ok) {
    throw new Error(answer.detail);
  }

  return answer;
}

export const desktop = {
  state: () => call("state"),
  server: (shared: boolean) => call("server", { shared }),
  join: (address: string, token: string) => call("join", { address, token }),
  leave: () => call("leave", {}),
};
