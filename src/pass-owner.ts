import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isPassName, type PassName } from "./pass-schedule";
import { isNumber, isRecord, isString } from "./util";

/** `<meta>/obd-passes.json`: the passes the Rust daemon `obd` runs in-process, rewritten by it after each clean tick. */
export const passMarkerPath = (meta: string) => join(meta, "obd-passes.json");

/** What obd can own: the tick passes, and the live stats export, which has its own timer in both servers. */
export type OwnedPass = PassName | "export";

const isOwnedPass = (s: string): s is OwnedPass => s === "export" || isPassName(s);

/** A marker not refreshed within this long is stale (obd wedged, or its pid reused), so its passes go back to the pass-tick child. */
export const MARKER_MAX_AGE_MS = 60_000;

/** The passes named by marker text whose owner `alive` says is running and whose heartbeat is fresh; empty for a missing, malformed or stale marker, so a crashed or wedged obd hands its passes back. */
export function ownedPasses(text: string | undefined, alive: (pid: number) => boolean, now: number): ReadonlySet<OwnedPass> {
  if (text === undefined) return new Set();

  try {
    const raw: unknown = JSON.parse(text);

    if (!isRecord(raw) || !isNumber(raw.pid) || !isNumber(raw.at) || !Array.isArray(raw.passes)) return new Set();

    if (now - raw.at > MARKER_MAX_AGE_MS || !alive(raw.pid)) return new Set();

    return new Set(raw.passes.filter(isString).filter(isOwnedPass));
  } catch {
    return new Set();
  }
}

/** `due` without the passes obd runs. */
export const withoutOwned = (due: readonly PassName[], owned: ReadonlySet<OwnedPass>): PassName[] => due.filter((p) => !owned.has(p));

/** The passes obd runs now, read from the meta dir. */
export function readOwnedPasses(meta: string, alive: (pid: number) => boolean, now = Date.now()): ReadonlySet<OwnedPass> {
  try {
    return ownedPasses(readFileSync(passMarkerPath(meta), "utf8"), alive, now);
  } catch {
    return new Set();
  }
}
