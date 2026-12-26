import { readFileSync } from "node:fs";
import path from "node:path";
import type { DocIndex } from "@/lib/docs";

const DIR = path.resolve(process.cwd(), "..", "..", "docs");

export function loadIndex(): DocIndex {
  return JSON.parse(readFileSync(path.join(DIR, "index.json"), "utf8"));
}

export function loadDoc(slug: string): string {
  return readFileSync(path.join(DIR, `${slug}.md`), "utf8");
}
