import * as ed25519 from "./vendor/noble-ed25519/index.js";
import { sha256, sha512 } from "./vendor/noble-hashes/sha2.js";

ed25519.hashes.sha512 = sha512;

const JOIN_TOKEN = /^syn_join_[0-9a-f]{64}$/;
const BUSY_RETRIES = 5;
const REQUEST_MS = 60_000;
const TRANSFER_MS = 900_000;
const MAX_BACKOFF_MS = 15_000;

const encoder = new TextEncoder();
const { bytesToHex, hexToBytes } = ed25519.etc;

export function hash(bytes) {
  return bytesToHex(sha256(bytes));
}

/** Like `hash`, off the thread of the page where the browser allows it. */
export async function digest(bytes) {
  if (!globalThis.crypto.subtle) {
    return hash(bytes);
  }

  return bytesToHex(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));
}

export function validJoin(token) {
  return JOIN_TOKEN.test(token);
}

export function createKey() {
  return bytesToHex(crypto.getRandomValues(new Uint8Array(32)));
}

export function wait(milliseconds, signal) {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", done);
      resolve();
    };

    const timer = setTimeout(done, milliseconds);

    signal?.addEventListener("abort", done);

    if (signal?.aborted) {
      done();
    }
  });
}

export class Rejected extends Error {
  constructor(status, reason) {
    super(`server answered ${status}${reason ? `: ${reason}` : ""}`);
    this.status = status;
  }
}

/** Calls the server as a node: every request is signed with the key of this browser. */
export class Client {
  constructor(base, join, key) {
    this.base = base;
    this.join = join;
    this.key = hexToBytes(key);
    this.publicKey = bytesToHex(ed25519.getPublicKey(this.key));
    this.cluster = hash(encoder.encode(`synapse cluster v1\n${join}`));
  }

  headers(method, url, body, joining) {
    const time = Math.floor(Date.now() / 1000);
    const nonce = bytesToHex(crypto.getRandomValues(new Uint8Array(16)));
    const target = `${url.pathname}${url.search}`;
    const message = ["synapse request v2", url.host, this.cluster, method, target, time, nonce, hash(body)].join("\n");

    const headers = {
      "x-synapse-cluster": this.cluster,
      "x-synapse-key": this.publicKey,
      "x-synapse-time": String(time),
      "x-synapse-nonce": nonce,
      "x-synapse-signature": bytesToHex(ed25519.sign(encoder.encode(message), this.key)),
    };

    if (joining) {
      headers["x-synapse-join"] = this.join;
      headers["content-type"] = "application/json";
    }

    if (url.pathname.endsWith("/complete")) {
      headers["content-type"] = "application/json";
    }

    return headers;
  }

  async attempt(method, path, body, { signal, timeout = REQUEST_MS, joining = false, keepalive = false }) {
    const url = new URL(path, this.base);
    const abort = new AbortController();
    const cancel = () => abort.abort();
    const timer = setTimeout(cancel, timeout);

    signal?.addEventListener("abort", cancel);

    if (signal?.aborted) {
      cancel();
    }

    try {
      const response = await fetch(url, {
        method,
        headers: this.headers(method, url, body, joining),
        body: method === "GET" ? undefined : body,
        signal: abort.signal,
        cache: "no-store",
        keepalive,
        credentials: "omit",
      });

      return { status: response.status, bytes: new Uint8Array(await response.arrayBuffer()) };
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener("abort", cancel);
    }
  }

  async send(method, path, body = new Uint8Array(0), options = {}) {
    for (let attempt = 1; ; attempt += 1) {
      const { status, bytes } = await this.attempt(method, path, body, options);

      if (status >= 200 && status < 300) {
        return { status, bytes };
      }

      if (status !== 503 || attempt > BUSY_RETRIES) {
        throw new Rejected(status, new TextDecoder().decode(bytes).trim().slice(0, 200));
      }

      await wait(attempt * 1000, options.signal);
    }
  }

  async persist(call, signal) {
    for (let delay = 1000; ; delay = Math.min(delay * 2, MAX_BACKOFF_MS)) {
      try {
        return await call();
      } catch (error) {
        if (error instanceof Rejected || !signal || signal.aborted) {
          throw error;
        }

        await wait(delay, signal);

        if (signal.aborted) {
          throw error;
        }
      }
    }
  }

  json(value) {
    return encoder.encode(JSON.stringify(value));
  }

  async register(request, signal) {
    const { bytes } = await this.send("POST", "/v1/agents/register", this.json(request), { joining: true, signal });

    return JSON.parse(new TextDecoder().decode(bytes)).agent_id;
  }

  async leave(agentId) {
    await this.send("POST", `/v1/agents/leave?agent_id=${encodeURIComponent(agentId)}`, undefined, { keepalive: true });
  }

  async next(agentId, seconds, signal) {
    const path = `/v1/tasks/next?agent_id=${encodeURIComponent(agentId)}&wait=${seconds}`;
    const { status, bytes } = await this.send("GET", path, undefined, { signal });

    return status === 204 ? null : JSON.parse(new TextDecoder().decode(bytes));
  }

  async module(sha) {
    return (await this.send("GET", `/v1/modules/${encodeURIComponent(sha)}`, undefined, { timeout: TRANSFER_MS })).bytes;
  }

  async input(taskId, name) {
    const path = `/v1/tasks/${taskId}/inputs/${encodeURIComponent(name)}`;

    return (await this.send("GET", path, undefined, { timeout: TRANSFER_MS })).bytes;
  }

  async output(taskId, agentId, attemptId, name, bytes, signal) {
    const path = `/v1/tasks/${taskId}/outputs/${encodeURIComponent(name)}`;
    const query = `agent_id=${encodeURIComponent(agentId)}&attempt_id=${attemptId}`;

    await this.persist(() => this.send("PUT", `${path}?${query}`, bytes, { timeout: TRANSFER_MS }), signal);
  }

  async heartbeat(taskId, agentId, attemptId) {
    const query = `agent_id=${encodeURIComponent(agentId)}&attempt_id=${attemptId}`;

    await this.send("POST", `/v1/tasks/${taskId}/heartbeat?${query}`);
  }

  async complete(taskId, completion, signal) {
    const body = this.json(completion);

    await this.persist(() => this.send("POST", `/v1/tasks/${taskId}/complete`, body), signal);
  }
}
