import { isMap, isScalar, LineCounter, parseDocument, YAMLParseError } from "yaml";

import { parseWorkflow, type Stage } from "@/lib/jobs";

export interface Problem {
  message: string;
  line?: number;
  column?: number;
}

export type Entry = [string, Stage];

function locate(text: string, message: string) {
  const counter = new LineCounter();
  const jobs = parseDocument(text, { lineCounter: counter }).get("jobs", true);

  if (!isMap(jobs)) {
    return {};
  }

  const [stage, other] = [...message.matchAll(/"([^"]*)"/g)].map((match) => match[1]);
  const pair = jobs.items.find((item) => isScalar(item.key) && String(item.key.value) === stage);

  if (!pair || !isScalar(pair.key)) {
    return {};
  }

  const field = message.includes("shards") ? "shards" : message.includes("depends on") && other ? "needs" : "";
  const value = field && isMap(pair.value) ? pair.value.get(field, true) : undefined;
  const offset = (value as { range?: number[] } | undefined)?.range?.[0] ?? pair.key.range?.[0];

  if (offset === undefined) {
    return {};
  }

  const { line, col } = counter.linePos(offset);

  return { line, column: col };
}

export function check(text: string): { stages: Entry[]; problem: Problem | null } {
  try {
    return { stages: [...parseWorkflow(text)], problem: null };
  } catch (failure) {
    if (failure instanceof YAMLParseError) {
      const position = failure.linePos?.[0];
      const message = failure.message.split("\n")[0].replace(/ at line \d+, column \d+:?$/, "");

      return { stages: [], problem: { message, line: position?.line, column: position?.col } };
    }

    const message = (failure as Error).message;

    return { stages: [], problem: { message, ...locate(text, message) } };
  }
}

export const describe = ({ line, column, message }: Problem) => (line ? `Line ${line}${column ? `, column ${column}` : ""}: ${message}` : message);
