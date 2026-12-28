import { Agent } from "./agent.js";
import { createKey, validJoin } from "./client.js";

const KEY = "synapse-worker-key";
const SETTINGS = "synapse-worker-settings";
const TOKEN = "synapse-worker-token";
const LOG_LINES = 50;

const $ = (id) => document.getElementById(id);
const fields = ["token", "name", "slots", "memory"];
const totals = { running: 0, completed: 0, failed: 0 };

let agent = null;
let state = ["not joined", ""];

function show(text, kind) {
  state = [text, kind];
  render();
}

function render() {
  const paused = agent && document.hidden;

  $("state").textContent = paused ? "paused, page hidden" : state[0];
  $("state").className = paused ? "paused" : state[1];
  $("totals").textContent = `${totals.running} running, ${totals.completed} completed, ${totals.failed} failed`;
}

function log(text) {
  const line = document.createElement("li");

  line.textContent = `${new Date().toLocaleTimeString()} ${text}`;
  $("log").prepend(line);

  while ($("log").children.length > LOG_LINES) {
    $("log").lastChild.remove();
  }
}

function key() {
  const saved = localStorage.getItem(KEY);

  if (/^[0-9a-f]{64}$/.test(saved ?? "")) {
    return saved;
  }

  const created = createKey();
  localStorage.setItem(KEY, created);

  return created;
}

function onEvent(event) {
  switch (event.type) {
    case "registered":
      show(`joined as ${event.agentId}`, "on");
      log(`joined as ${event.agentId}`);
      break;
    case "online":
      show("joined", "on");
      break;
    case "offline":
      show("no connection, trying again", "off");
      log(event.error.message);
      break;
    case "refused":
      leave();
      $("error").textContent =
        event.error.status === 426
          ? "This page and the server are of different versions. Reload the page."
          : event.error.status === 409
          ? "Another tab of this browser joined the cluster, so this one stopped."
          : "The server refused this browser. Check the join token and the clock of this device. A revoked browser cannot come back.";
      break;
    case "started":
      totals.running += 1;
      log(`task ${event.taskId} started`);
      break;
    case "finished":
      totals.running -= 1;
      totals[event.outcome === "Completed" ? "completed" : "failed"] += 1;
      log(`task ${event.taskId}: ${event.outcome} in ${event.elapsed} ms`);
      break;
    case "dropped":
      totals.running -= 1;
      log(`task ${event.taskId}: ${event.error.message}`);
      break;
  }

  render();
}

function editing(enabled) {
  for (const field of fields) {
    $(field).disabled = !enabled;
  }

  $("start").hidden = !enabled;
  $("stop").hidden = enabled;
}

function leave() {
  agent?.stop();
  agent = null;
  editing(true);
  show("not joined", "");
}

function join() {
  const token = $("token").value.trim();

  $("error").textContent = "";

  if (!validJoin(token)) {
    $("error").textContent = token.startsWith("syn_admin_")
      ? "This is the admin token, which controls the whole cluster. Use the join token."
      : "This is not a join token. It starts with syn_join_.";

    return;
  }

  const settings = { name: $("name").value.trim(), slots: $("slots").value, memory: $("memory").value };

  localStorage.setItem(SETTINGS, JSON.stringify(settings));
  sessionStorage.setItem(TOKEN, token);

  agent = new Agent({
    base: location.origin,
    join: token,
    key: key(),
    name: settings.name,
    slots: Number(settings.slots),
    memoryMb: Number(settings.memory),
    spawn: () => new Worker("/worker/task-worker.js", { type: "module" }),
    onEvent,
  });

  agent.setActive(!document.hidden);
  editing(false);
  show("joining", "");
  agent.run();
}

function restore() {
  const hash = location.hash.slice(1);
  let settings = {};

  try {
    settings = JSON.parse(localStorage.getItem(SETTINGS)) ?? {};
  } catch {
    localStorage.removeItem(SETTINGS);
  }

  $("name").value = settings.name ?? `browser-${createKey().slice(0, 4)}`;
  $("slots").max = navigator.hardwareConcurrency || 1;
  $("slots").value = Math.min(settings.slots ?? 1, $("slots").max);
  $("memory").value = settings.memory ?? 512;
  $("token").value = validJoin(hash) ? hash : (sessionStorage.getItem(TOKEN) ?? "");

  if (hash) {
    history.replaceState(null, "", location.pathname);
  }
}

$("form").addEventListener("submit", (event) => {
  event.preventDefault();
  join();
});

$("stop").addEventListener("click", leave);

document.addEventListener("visibilitychange", () => {
  agent?.setActive(!document.hidden);
  render();
});

window.addEventListener("pagehide", leave);

window.addEventListener("beforeunload", (event) => {
  if (totals.running > 0) {
    event.preventDefault();
  }
});

restore();
