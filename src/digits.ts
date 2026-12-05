import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonNumber, isJsonObject, parseJson } from "./json";
import { metaDir } from "./paths";

/**
 * The hotkey number the sidebar shows on each workspace card. The sidebar publishes it (its sort mode and lane facts are its own),
 * so the @prs panel names the same workspace for the same number. Light: node builtins and `paths.ts` only.
 */
export const digitsPath = (): string => join(metaDir(), "sidebar-digits.json");

/** A list entry as far as numbering goes. */
export interface DigitEntry {
  tab: string;
  /** `orchestration` for the pinned tabs, which have no number. */
  section: string;
}

/** Workspace name to its number (from 1), counting the list in order and skipping the orchestration tabs. */
export function digitsOf(list: readonly DigitEntry[]): Map<string, number> {
  const out = new Map<string, number>();

  for (const e of list) {
    if (e.section !== "orchestration") out.set(e.tab, out.size + 1);
  }

  return out;
}

/** The published numbers; undefined when none were published or the file is unreadable. */
export function readDigits(path: string = digitsPath()): ReadonlyMap<string, number> | undefined {
  try {
    const raw = parseJson(readFileSync(path, "utf8"));

    if (!isJsonObject(raw)) return undefined;

    return new Map(Object.entries(raw).flatMap(([ws, n]) => (isJsonNumber(n) && Number.isInteger(n) ? [[ws, n] as const] : [])));
  } catch {
    return undefined;
  }
}

/** Publish `list`'s numbers, writing only when they changed. Never throws: a failed write leaves the old file, and the panel falls back. */
export function publishDigits(list: readonly DigitEntry[], path: string = digitsPath()): void {
  try {
    const next = JSON.stringify(Object.fromEntries(digitsOf(list)));
    let current: string | undefined;

    try {
      current = readFileSync(path, "utf8");
    } catch {
      current = undefined;
    }

    if (current === next) return;
    mkdirSync(metaDir(), { recursive: true });
    const tmp = `${path}.${process.pid}.tmp`;
    writeFileSync(tmp, next);
    renameSync(tmp, path);
  } catch {
    // the numbers are a courtesy to another pane
  }
}
