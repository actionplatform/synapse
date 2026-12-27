import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";

import { evaluate, Lookup, template, unwrap } from "@/features/workflows/translate/expression";
import { detect, translate } from "@/features/workflows/translate/index";
import { matrices } from "@/features/workflows/translate/matrix";
import { Dynamic, quote, Unsupported, variable, words } from "@/features/workflows/translate/shell";

const { parse } = createRequire(new URL("../../../apps/dashboard/package.json", import.meta.url))("yaml");

const own = new URL("./fixtures/", import.meta.url);
const dashboard = new URL("../../../apps/dashboard/tests/fixtures/", import.meta.url);
const load = (root, path) => readFileSync(new URL(path, root), "utf8");
const save = (name, value) => writeFileSync(new URL(`expected/${name}.json`, own), `${JSON.stringify(value, null, 2)}\n`);

const reader = (item) => async (repository, _, path) => {
  if (repository === "acme/fails") {
    throw new Error("GitHub answered 500\nfor a file");
  }

  const places = [new URL(`repositories/${repository}/${path}`, own), new URL(`pipelines/${repository}/${path}`, dashboard)];
  const found = item.local ? new URL(`${item.local}/${path}`, dashboard) : places.find((place) => existsSync(place));

  return found ? readFileSync(found, "utf8") : item.stub ? "name: stub\nruns:\n  using: node24\n  main: dist/index.js\n" : null;
};

function compact(command) {
  const end = command.indexOf("\ntrap '");

  if (end < 0) {
    return { command };
  }

  const functions = [...command.slice(0, end).matchAll(/^(sy_\w+)\(\)/gm)].map(([, name]) => name);

  return { command: command.slice(end + 1), functions: functions.join(" "), sha256: createHash("sha256").update(command).digest("hex") };
}

const ordered = ({ stages, notes, parameters, sources, checkout }) => ({
  stages: stages.map(([name, stage]) => [name, { ...stage, ...compact(stage.command) }]),
  notes,
  parameters: parameters.map(({ name, description, type, options, value, required }) => ({ name, description, type, options, value, required })),
  sources,
  checkout,
});

for (const item of JSON.parse(load(own, "cases.json"))) {
  const text = item.dashboard ? load(dashboard, item.dashboard) : load(own, `workflows/${item.workflow}`);
  const options = { repository: item.repository ?? "", ref: item.ref ?? "", inputs: item.inputs ?? {}, read: reader(item) };
  const { plan, problem } = await translate(text, item.format ?? "github", options);

  save(item.name, { plan: ordered(plan), problem });
}

const helpers = JSON.parse(load(own, "helpers.json"));
const contexts = { ...helpers.contexts, run: new Lookup((name) => variable(name)) };

const attempt = (action, readable = true) => {
  try {
    const value = action();

    return value instanceof Dynamic ? { word: value.word, test: value.test } : { value: JSON.stringify(value) };
  } catch (failure) {
    return { error: failure instanceof Unsupported || readable ? failure.message : "unreadable" };
  }
};

save("helpers", {
  expressions: helpers.expressions.map((text) => [text, attempt(() => evaluate(text, contexts))]),
  templates: helpers.templates.map((text) => [text, attempt(() => template(text, contexts))]),
  unwraps: helpers.unwraps.map((text) => [text, unwrap(text)]),
  quotes: helpers.quotes.map((text) => [text, quote(text)]),
  words: helpers.words.map((text) => [text, words(text)]),
  matrices: helpers.matrices.map((value) => [JSON.stringify(value), attempt(() => matrices(value))]),
  yaml: helpers.yaml.map((text) => [text, attempt(() => parse(text), false)]),
});

save("formats", JSON.parse(load(own, "formats.json")).map((text) => [text, detect(text)]));

const snippets = [];

for (const text of JSON.parse(load(own, "snippets.json"))) {
  const source = text.startsWith("pipeline") ? text : `pipeline {\n  agent any\n  stages {\n    stage('A') {\n      ${text}\n    }\n  }\n}\n`;
  const { plan, problem } = await translate(source, "jenkins", { repository: "", ref: "refs/heads/release/1.2", inputs: { GIVEN: "from input" }, read: async () => null });

  const stages = plan.stages.map(([name, { command, needs, runsOn, image, timeoutSecs, when }]) => {
    return { name, needs, runsOn, image, timeoutSecs, when, command: command.slice(command.indexOf("export WORKSPACE=")) };
  });

  snippets.push([text, { stages, notes: plan.notes.map(({ level, message }) => `${level}: ${message}`), checkout: plan.checkout, problem }]);
}

save("snippets", snippets);
