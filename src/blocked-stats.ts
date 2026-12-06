/**
 * What each Bash call waited on rather than worked on: the check queue (a `overbridge check`'s queue wait, from its check record),
 * CI (an `overbridge ci wait` or a `--watch` call, the whole call) and the user (a permission prompt or question raised during the call).
 * Folded at read time from the records the hook and `overbridge check` already write, so the hook stays as light as it was. Pure.
 */
import { callRows, secs, type CallRow } from "./call-stats";
import { type CheckRecord, foldHistory, type HistoryRecord, WaitKind, type WaitSpan } from "./history";
import { percentile } from "./review-metrics";

export const Blocker = { Queue: "queue", Ci: "ci", User: "user" } as const;

export type Blocker = (typeof Blocker)[keyof typeof Blocker];

export interface BlockedCall {
  ws: string;
  id: string;
  label: string;
  /** The whole call's time. */
  ms: number;
  queueMs: number;
  ciMs: number;
  userMs: number;
}

const BLOCKERS: readonly Blocker[] = [Blocker.Queue, Blocker.Ci, Blocker.User];

const CHECK_LABEL = "overbridge check";

/** An `overbridge ci wait`, a `gh pr checks --watch` or a `gh run watch`: a call that is CI's time from start to end. */
const CI_WAIT = /\bci wait\b|\bpr checks\b.*--watch|\brun watch\b/;

const overlap = (aStart: number, aEnd: number, bStart: number, bEnd: number) => Math.max(0, Math.min(aEnd, bEnd) - Math.max(aStart, bStart));

/**
 * Each finished Bash call with the time it spent blocked, by kind. A call that never waited is left out. A check record and a
 * prompt each belong to one call, so parallel calls do not both claim them: a record goes to the first call it ended inside, a
 * wait to the call it overlaps most (the earlier one on a tie).
 */
export function blockedCalls(ws: string, records: readonly HistoryRecord[]): BlockedCall[] {
  const rows = callRows(ws, records).filter((r: CallRow) => r.tool === "Bash");
  const checks = records.filter((r): r is CheckRecord => r.kind === "check");
  const waits: WaitSpan[] = foldHistory(records).turns.flatMap((t) => t.waits).filter((w) => w.kind === WaitKind.Permission || w.kind === WaitKind.Question);
  const user = new Map<string, number>();
  const queue = new Map<string, number>();

  for (const w of waits) {
    const owner = rows.map((r) => ({ r, o: overlap(r.start, r.end, w.start, w.end) })).filter((x) => x.o > 0).sort((a, b) => b.o - a.o || a.r.start - b.r.start)[0];

    if (owner) user.set(owner.r.id, (user.get(owner.r.id) ?? 0) + owner.o);
  }

  // a check record is written when its run ends, inside the call
  for (const c of checks) {
    const owner = rows.find((r) => r.label === CHECK_LABEL && r.start <= c.at && c.at <= r.end);

    if (owner) queue.set(owner.id, (queue.get(owner.id) ?? 0) + c.queuedMs);
  }

  return rows.flatMap((r): BlockedCall[] => {
    const ms = r.end - r.start;
    const userMs = Math.min(user.get(r.id) ?? 0, ms);
    // the whole call is CI's, less the time a prompt held it
    const ciMs = CI_WAIT.test(r.pattern ?? r.label) ? ms - userMs : 0;
    const blocked: BlockedCall = { ws, id: r.id, label: r.label, ms, queueMs: Math.min(queue.get(r.id) ?? 0, ms - userMs), ciMs, userMs };

    return blocked.queueMs + blocked.ciMs + blocked.userMs > 0 ? [blocked] : [];
  });
}

export interface BlockedTally {
  blocker: Blocker;
  calls: number;
  /** Time spent blocked, across those calls. */
  blockedMs: number;
  /** Those calls' whole time. */
  callMs: number;
  p50: number;
  p95: number;
}

/** Blocked time per kind, largest first. */
export function blockedTallies(calls: readonly BlockedCall[]): BlockedTally[] {
  const pick: Record<Blocker, (c: BlockedCall) => number> = { queue: (c) => c.queueMs, ci: (c) => c.ciMs, user: (c) => c.userMs };

  return BLOCKERS
    .flatMap((blocker): BlockedTally[] => {
      const hit = calls.filter((c) => pick[blocker](c) > 0);

      if (hit.length === 0) return [];

      const d = hit.map(pick[blocker]).sort((a, b) => a - b);

      return [{ blocker, calls: hit.length, blockedMs: d.reduce((s, x) => s + x, 0), callMs: hit.reduce((s, c) => s + c.ms, 0), p50: percentile(d, 50) ?? 0, p95: percentile(d, 95) ?? 0 }];
    })
    .sort((a, b) => b.blockedMs - a.blockedMs);
}

export function blockedLines(calls: readonly BlockedCall[]): string[] {
  const tallies = blockedTallies(calls);

  return [
    "Bash calls by what they waited on: the check queue, CI (ci wait, --watch) or the user (a prompt raised during the call)",
    "  calls  blocked  of call time    p50    p95  blocked on",
    ...(tallies.length ? tallies.map((t) => `  ${String(t.calls).padStart(5)} ${secs(t.blockedMs).padStart(8)} ${secs(t.callMs).padStart(12)} ${secs(t.p50).padStart(6)} ${secs(t.p95).padStart(6)}  ${t.blocker}`) : ["  none"]),
  ];
}
