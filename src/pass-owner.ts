import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isNumber, isRecord } from "./util";

/** A marker not refreshed within this long is stale (obd wedged, or its pid reused), so the sidebars take the watch tick back. */
const MARKER_MAX_AGE_MS = 60_000;

/** `<meta>/obd-watch.json`: written by the obd that runs the watch tick itself, refreshed on each of its polls. */
const watchMarkerPath = (meta: string) => join(meta, "obd-watch.json");

/** Whether marker text names an obd that is running and polling: a missing, malformed or stale marker hands the tick back to the sidebars. */
export function ownsWatch(text: string | undefined, alive: (pid: number) => boolean, now: number): boolean {
  if (text === undefined) return false;

  try {
    const raw: unknown = JSON.parse(text);

    return isRecord(raw) && isNumber(raw.pid) && isNumber(raw.at) && now - raw.at <= MARKER_MAX_AGE_MS && alive(raw.pid);
  } catch {
    return false;
  }
}

/** Whether obd runs the watch tick now, read from the meta dir. */
export function obdOwnsWatch(meta: string, alive: (pid: number) => boolean, now = Date.now()): boolean {
  try {
    return ownsWatch(readFileSync(watchMarkerPath(meta), "utf8"), alive, now);
  } catch {
    return false;
  }
}
