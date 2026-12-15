import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isPassName, type PassName } from "./pass-schedule";
import { isNumber, isRecord, isString } from "./util";

/** `<meta>/obd-passes.json`: the passes the Rust daemon `obd` runs in-process, written by it while it lives. */
export const passMarkerPath = (meta: string) => join(meta, "obd-passes.json");

/** The passes named by marker text whose owner `alive` says is running; empty for a missing, malformed or stale marker, so a crashed obd hands its passes back. */
export function ownedPasses(text: string | undefined, alive: (pid: number) => boolean): ReadonlySet<PassName> {
  if (text === undefined) return new Set();

  try {
    const raw: unknown = JSON.parse(text);

    if (!isRecord(raw) || !isNumber(raw.pid) || !Array.isArray(raw.passes) || !alive(raw.pid)) return new Set();

    return new Set(raw.passes.filter(isString).filter(isPassName));
  } catch {
    return new Set();
  }
}

/** The passes obd runs now, read from the meta dir. */
export function readOwnedPasses(meta: string, alive: (pid: number) => boolean): ReadonlySet<PassName> {
  try {
    return ownedPasses(readFileSync(passMarkerPath(meta), "utf8"), alive);
  } catch {
    return new Set();
  }
}
