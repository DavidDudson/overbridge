import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, type JsonValue, numberField, parseJson } from "./json";
import { metaDir } from "./paths";
import { type Color, colorize, dim, fit } from "./term";
import { ICON } from "./icons";
import { windowProgress, type WorkingHours, workingTimeText } from "./working-hours";

/**
 * Claude's usage limits, shown at the foot of the sidebar. Claude's statusline script writes
 * `<meta>/limits.json` (the limits are per account, so any session will do):
 * `{"at": <ms>, "fiveHour": {"pct": 42, "resetsAt": <epoch s>}, "weekly": {...}}`.
 */

export interface Limit {
  pct: number;
  /** Epoch seconds. */
  resetsAt: number;
}

export interface Limits {
  at: number;
  fiveHour?: Limit;
  weekly?: Limit;
}

export const FIVE_HOUR_SECS = 5 * 3600;
export const WEEK_SECS = 7 * 86400;

// the five-hour window opens at the first message, so it always falls inside use and keeps wall time
export const hoursFor = (which: "fiveHour" | "weekly", hours: WorkingHours | undefined): WorkingHours | undefined => (which === "weekly" ? hours : undefined);

/** Limits last written longer ago than this are shown as unknown. */
const LIMITS_STALE_MS = 6 * 3600_000;

const limitsFile = () => join(metaDir(), "limits.json");

const limit = (raw: JsonValue | undefined): Limit | undefined => {
  if (!isJsonObject(raw)) return undefined;
  const pct = numberField(raw, "pct");
  const resetsAt = numberField(raw, "resetsAt");

  return pct !== undefined && resetsAt !== undefined ? { pct, resetsAt } : undefined;
};

export function readLimits(path = limitsFile()): Limits | undefined {
  try {
    const raw = parseJson(readFileSync(path, "utf8"));

    if (!isJsonObject(raw)) return undefined;
    const obj = raw;
    const result: Limits = { at: numberField(obj, "at") ?? 0 };
    const fiveHour = limit(obj.fiveHour);
    const weekly = limit(obj.weekly);

    if (fiveHour) result.fiveHour = fiveHour;

    if (weekly) result.weekly = weekly;

    return result;
  } catch {
    return undefined;
  }
}

/** "2h10m" or "3d4h". */
export function timeLeft(secs: number): string {
  const s = Math.max(0, Math.floor(secs));

  return s >= 86400 ? `${Math.floor(s / 86400)}d${Math.floor((s % 86400) / 3600)}h` : `${Math.floor(s / 3600)}h${Math.floor((s % 3600) / 60)}m`;
}

/**
 * Green below 75% projected usage at reset, yellow below 100%, red at or above (or 90% used).
 * Early in a window (under 10% elapsed) the projection is noise, so raw usage stands in.
 */
export function leftText(resetsAtSecs: number, windowSecs: number, nowSecs: number, hours?: WorkingHours): string {
  return hours ? workingTimeText(windowProgress(resetsAtSecs, windowSecs, nowSecs, hours).leftSecs) : timeLeft(resetsAtSecs - nowSecs);
}

export function limitColor(l: Limit, windowSecs: number, nowSecs: number, hours?: WorkingHours): Color {
  const { elapsedSecs, leftSecs } = windowProgress(l.resetsAt, windowSecs, nowSecs, hours);
  const totalSecs = elapsedSecs + leftSecs;
  const projected = elapsedSecs > 0 && elapsedSecs * 10 >= totalSecs ? (l.pct * totalSecs) / elapsedSecs : l.pct;

  if (l.pct >= 90 || projected >= 100) return "red";

  return projected >= 75 ? "yellow" : "green";
}

interface RowSpec {
  icon: string;
  name: string;
  limit: Limit | undefined;
  windowSecs: number;
  hours?: WorkingHours | undefined;
}

function row({ icon, name, limit: l, windowSecs, hours }: RowSpec, nowSecs: number, width: number): string {
  if (!l || l.resetsAt <= nowSecs) return dim(fit(`${icon} ${name} –`, width));
  const text = fit(`${icon} ${name} ${l.pct}% ${leftText(l.resetsAt, windowSecs, nowSecs, hours)}`, width);

  return colorize(text, limitColor(l, windowSecs, nowSecs, hours));
}

/** The two limit rows, each fitted to `width`. */
export function limitRows(limits: Limits | undefined, width: number, now = Date.now(), hours?: WorkingHours): string[] {
  const fresh = limits && now - limits.at < LIMITS_STALE_MS ? limits : undefined;
  const secs = now / 1000;

  return [
    row({ icon: ICON.Hourglass, name: "Hourly", limit: fresh?.fiveHour, windowSecs: FIVE_HOUR_SECS, hours: hoursFor("fiveHour", hours) }, secs, width),
    row({ icon: ICON.Calendar, name: "Weekly", limit: fresh?.weekly, windowSecs: WEEK_SECS, hours: hoursFor("weekly", hours) }, secs, width),
  ];
}
