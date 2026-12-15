/**
 * The shadow comparison of the Rust guard (`rust.hook: shadow`): how many calls were compared, how many mismatched and for which
 * rule, and whether the cutover gate holds. Pure; `src/shadow-stats-run.ts` reads the files. A compared call is one `impl: rust`
 * guard run in the hook timing files (`ob guard-shadow` writes it for every call it judges); a mismatch or a failed run is a record
 * in `<meta>/guard-shadow/<ws>.jsonl`. Neither holds command text.
 */

/** The gate before `rust.hook: on`: this many compared calls over this many days, with no mismatch or failed run since they began. */
export const GATE_CALLS = 5000;
export const GATE_DAYS = 7;

const DAY_MS = 86_400_000;

/** One line of `<meta>/guard-shadow/<ws>.jsonl`; only what the fold reads. */
export interface ShadowRecord {
  at: number;
  kind: "verdict" | "reason" | "error";
  rule?: string;
}

export interface RuleCount {
  rule: string;
  count: number;
}

export interface ShadowSummary {
  /** Calls the Rust guard judged and compared, all time. */
  compared: number;
  mismatches: number;
  /** Shadow runs that failed (no verdict was compared). */
  errors: number;
  /** Mismatches by rule id, most first. */
  byRule: RuleCount[];
  /** Compared calls since the last mismatch or error: the gate counts these. */
  calls: number;
  /** Days those calls span (first to last). */
  days: number;
  /** Whether the gate holds: `GATE_CALLS` calls over `GATE_DAYS` days with nothing wrong since they began. */
  ready: boolean;
}

/** The summary for shadow records and the times (epoch ms) of the Rust runs; undefined when shadow has produced nothing. */
export function shadowSummary(records: readonly ShadowRecord[], runs: readonly number[]): ShadowSummary | undefined {
  if (records.length === 0 && runs.length === 0) return undefined;

  const wrong = records.filter((r) => r.kind !== "error");
  const reset = records.reduce((latest, r) => Math.max(latest, r.at), 0);
  const since = runs.filter((at) => at > reset);
  const counts = new Map<string, number>();

  for (const r of wrong) counts.set(r.rule ?? "other", (counts.get(r.rule ?? "other") ?? 0) + 1);

  const days = since.length === 0 ? 0 : (Math.max(...since) - Math.min(...since)) / DAY_MS;

  return {
    compared: runs.length,
    mismatches: wrong.length,
    errors: records.length - wrong.length,
    byRule: [...counts].map(([rule, count]) => ({ rule, count })).sort((a, b) => b.count - a.count || a.rule.localeCompare(b.rule)),
    calls: since.length,
    days: Math.round(days * 10) / 10,
    ready: since.length >= GATE_CALLS && days >= GATE_DAYS,
  };
}

const count = (n: number) => n.toLocaleString("en-US");

/** The summary as one screen line. */
export function shadowLine(s: ShadowSummary): string {
  const bad = s.mismatches + s.errors === 0 ? "0 mismatches" : `${s.mismatches} mismatch${s.mismatches === 1 ? "" : "es"}${s.errors ? `, ${s.errors} failed run${s.errors === 1 ? "" : "s"}` : ""}`;
  const top = s.byRule.slice(0, 3).map((r) => `${r.rule} ${r.count}`).join(", ");

  return `shadow guard: ${count(s.compared)} compared · ${bad}${top ? ` (${top})` : ""} · gate ${count(s.calls)}/${count(GATE_CALLS)} calls, ${s.days}/${GATE_DAYS} days: ${s.ready ? "ready" : "not ready"}`;
}
