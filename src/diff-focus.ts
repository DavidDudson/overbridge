/**
 * The file an agent just changed, handed to the diff viewer. A Claude Code mod (or anything else) runs
 * `overbridge diff-focus <path>`, which writes `<meta>/diff-focus/<ws>.json`; `overbridge diff-viewer` polls it, reads git
 * again and jumps to that file. `recent` keeps the last files, newest first, so the viewer can step back through them.
 */
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString, numberField, parseJson } from "./json";

export interface DiffFocus {
  /** Bumps on every write, so the viewer sees a repeat of the same file as new. */
  seq: number;
  /** Absolute paths, newest first, without repeats. */
  recent: string[];
}

export const RECENT_MAX = 30;

export const diffFocusPath = (meta: string, ws: string) => join(meta, "diff-focus", `${ws}.json`);

export function parseFocus(text: string): DiffFocus | undefined {
  try {
    const raw = parseJson(text);

    if (!isJsonObject(raw)) return undefined;

    const recent = Array.isArray(raw.recent) ? raw.recent.filter(isJsonString) : [];

    return { seq: numberField(raw, "seq") ?? 0, recent };
  } catch {
    return undefined;
  }
}

export function readFocus(meta: string, ws: string): DiffFocus | undefined {
  try {
    return parseFocus(readFileSync(diffFocusPath(meta, ws), "utf8"));
  } catch {
    return undefined;
  }
}

/** The focus after `path` changed: it leads `recent`, any earlier entry of it is dropped, the list is capped. */
export const focusWith = (prev: DiffFocus | undefined, path: string): DiffFocus => ({
  seq: (prev?.seq ?? 0) + 1,
  recent: [path, ...(prev?.recent ?? []).filter((p) => p !== path)].slice(0, RECENT_MAX),
});

export function writeFocus(meta: string, ws: string, path: string): DiffFocus {
  const file = diffFocusPath(meta, ws);
  const tmp = `${file}.${process.pid}.tmp`;
  const next = focusWith(readFocus(meta, ws), path);

  mkdirSync(join(meta, "diff-focus"), { recursive: true });

  try {
    writeFileSync(tmp, JSON.stringify(next));
    renameSync(tmp, file);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }

  return next;
}
