// How the sidebar and the watch digest count and date stored requests. Pure.
import { effectiveStatus, type RequestRecord, Status } from "./request-store";

export function ageText(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));

  return s < 90 ? `${s}s` : s < 5400 ? `${Math.round(s / 60)}m` : `${Math.round(s / 3600)}h`;
}

/** Requests waiting, and how many of them are tainted. */
export interface Waiting {
  count: number;
  tainted: number;
}

/** The sidebar's count: requests the user has to decide (pending, or a sudo command shown to be run by hand), and whether any is tainted. */
export function waitingCount(records: readonly RequestRecord[], now: number): Waiting {
  const rows = records.filter((r) => [Status.Pending, Status.Manual].includes(effectiveStatus(r, now)));

  return { count: rows.length, tainted: rows.filter((r) => r.tainted).length };
}
