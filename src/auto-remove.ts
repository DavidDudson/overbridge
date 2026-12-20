import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonNumber, isJsonObject, isJsonString, parseJson } from "./json";

/** What the last keep tick found: the ended workspaces kept for unsaved work, and those a check or removal failed on. */
export interface ReapResult {
  unsaved: ReadonlySet<string>;
  /** Workspace to the message of what failed. */
  faults: ReadonlyMap<string, string>;
}

/** How long the reaper's marks stay true: a tick that stopped leaves the cards unmarked rather than stale. */
export const REAP_MARKS_MAX_AGE_MS = 60_000;

/** The marks `ob keep tick` left in `reap.json`, or none when there are none, they are unreadable or older than `REAP_MARKS_MAX_AGE_MS`. */
export function readReapMarks(meta: string, nowMs: number = Date.now()): ReapResult {
  const none: ReapResult = { unsaved: new Set(), faults: new Map() };

  try {
    const raw = parseJson(readFileSync(join(meta, "reap.json"), "utf8"));

    if (!isJsonObject(raw) || !isJsonNumber(raw.at) || nowMs - raw.at > REAP_MARKS_MAX_AGE_MS || !Array.isArray(raw.unsaved) || !isJsonObject(raw.faults)) return none;
    const faults = raw.faults;

    return {
      unsaved: new Set(raw.unsaved.filter(isJsonString)),
      faults: new Map(Object.keys(faults).flatMap((ws) => (isJsonString(faults[ws]) ? [[ws, faults[ws]] as const] : []))),
    };
  } catch {
    return none;
  }
}
