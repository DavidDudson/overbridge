import { Outcome, outcomeOf } from "./check-tickets";
import { type CheckRecord, type HistoryRecord, type HistoryStore, historyStore } from "./history";
import { Action, Keyset, legendOf } from "./keys";
import { percentile } from "./review-metrics";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { VIEW_CHROME, type ListCursor, type ViewFrame } from "./perf-views";
import { bold, boxBottom, boxRow, boxTop, dim, fit, inverse } from "./term";

/**
 * The Stats tab's timeouts view: for each repo and check command, how often `overbridge check` stopped it at its time limit
 * (exit 124), for using no CPU (stall, 137) or gave up waiting for a turn in the queue (75), against how many runs it had.
 * Folded from the check records of the window, so it needs no field in `perf.json`.
 */

export interface TimeoutRow {
  repo: string;
  command: string;
  runs: number;
  passed: number;
  failed: number;
  timedOut: number;
  stalled: number;
  gaveUp: number;
  killed: number;
  /** timedOut + stalled + gaveUp: the runs the queue pushed back. */
  stopped: number;
  /** Share of runs that were stopped, 0 to 100. */
  hitPct: number;
  /** The longest time limit a run had, in seconds. */
  limitS?: number;
  /** The longest passing run, ms. */
  slowestPassMs?: number;
  p95RunMs?: number;
  lastStopAt?: number;
}

const checkOf = (r: HistoryRecord): CheckRecord | undefined => (r.kind === "check" ? r : undefined);

const STOPS: readonly Outcome[] = [Outcome.TimedOut, Outcome.Stalled, Outcome.GaveUp];

/** One row per repo and command, from the check records in `records`. */
export function timeoutRows(records: readonly CheckRecord[]): TimeoutRow[] {
  const by = new Map<string, CheckRecord[]>();

  for (const r of records) {
    const key = `${r.repo} :: ${r.full ?? r.command}`;
    by.set(key, [...(by.get(key) ?? []), r]);
  }

  return [...by.values()]
    .map((rs) => {
      const first = rs[0]!;
      const count = (o: Outcome) => rs.filter((r) => outcomeOf(r) === o).length;
      const stoppedRuns = rs.filter((r) => STOPS.includes(outcomeOf(r)));
      const passes = rs.filter((r) => outcomeOf(r) === Outcome.Passed).map((r) => r.runMs);
      const ran = rs.filter((r) => outcomeOf(r) !== Outcome.GaveUp).map((r) => r.runMs);
      const limits = rs.flatMap((r) => (r.limitS === undefined ? [] : [r.limitS]));

      const row: TimeoutRow = {
        repo: first.repo,
        command: first.full ?? first.command,
        runs: rs.length,
        passed: passes.length,
        failed: count(Outcome.Failed),
        timedOut: count(Outcome.TimedOut),
        stalled: count(Outcome.Stalled),
        gaveUp: count(Outcome.GaveUp),
        killed: count(Outcome.Killed),
        stopped: stoppedRuns.length,
        hitPct: Math.round((stoppedRuns.length / rs.length) * 100),
      };

      if (limits.length) row.limitS = Math.max(...limits);

      if (passes.length) row.slowestPassMs = Math.max(...passes);

      const p95 = percentile(ran, 95);

      if (p95 !== undefined) row.p95RunMs = p95;

      if (stoppedRuns.length) row.lastStopAt = Math.max(...stoppedRuns.map((r) => r.at));

      return row;
    })
    .toSorted((a, b) => b.stopped - a.stopped || b.runs - a.runs);
}

const secs = (ms: number | undefined) => (ms === undefined ? "-" : `${Math.round(ms / 1_000)}s`);

export const TIMEOUT_COLUMNS: readonly Column<TimeoutRow>[] = [
  { id: "repo", label: "repo", kind: ColumnKind.String, value: (r) => r.repo },
  { id: "command", label: "command", kind: ColumnKind.String, value: (r) => r.command },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: (r) => r.runs },
  { id: "timeout", label: "timeout", kind: ColumnKind.Count, value: (r) => r.timedOut },
  { id: "stall", label: "stall", kind: ColumnKind.Count, value: (r) => r.stalled },
  { id: "gaveup", label: "gave up", kind: ColumnKind.Count, value: (r) => r.gaveUp },
  { id: "hit", label: "hit%", kind: ColumnKind.Number, value: (r) => r.hitPct },
  { id: "limit", label: "limit", kind: ColumnKind.Duration, value: (r) => r.limitS },
  { id: "slowest", label: "slowest ok", kind: ColumnKind.Duration, value: (r) => r.slowestPassMs },
  { id: "last", label: "last", kind: ColumnKind.Number, value: (r) => r.lastStopAt },
];

export const TIMEOUT_PRESETS: readonly string[] = ["timeout", "hit", "gaveup", "stall", "runs", "last"];

/** Most-stopped first. */
export const TIMEOUT_DEFAULT: SortState = { column: "timeout", desc: true };

export const listTimeouts = (rows: readonly TimeoutRow[], sort: SortState | undefined = TIMEOUT_DEFAULT): TimeoutRow[] => sortRows([...rows], TIMEOUT_COLUMNS, sort);

/** The rows for the window that starts at `sinceMs` (0 for all). */
export function timeoutView(sinceMs: number, history: HistoryStore = historyStore()): TimeoutRow[] {
  return timeoutRows(history.workspaces().flatMap((ws) => history.read(ws, sinceMs).flatMap((r) => checkOf(r) ?? [])));
}

/** Columns besides the command, with their separators. */
const FIXED = 12 + 5 + 7 + 5 + 7 + 5 + 6 + 10 + 5 + 9;

const ago = (at: number, now = Date.now()) => {
  const m = Math.max(0, Math.round((now - at) / 60_000));

  return m < 60 ? `${m}m` : m < 1_440 ? `${Math.round(m / 60)}h` : `${Math.round(m / 1_440)}d`;
};

const cmdWidthOf = (inner: number) => Math.max(8, inner - FIXED);

const line = (r: TimeoutRow, inner: number) => {
  const w = cmdWidthOf(inner);

  return [r.repo.slice(0, 12).padEnd(12), r.command.slice(0, w).padEnd(w), String(r.runs).padStart(5), String(r.timedOut).padStart(7), String(r.stalled).padStart(5), String(r.gaveUp).padStart(7), `${r.hitPct}%`.padStart(5), secs(r.limitS === undefined ? undefined : r.limitS * 1_000).padStart(6), secs(r.slowestPassMs).padStart(10), r.lastStopAt ? ago(r.lastStopAt).padStart(5) : "    -"].join(" ");
};

const cell = (sort: SortState | undefined, label: string, padded: string, id: string) => markCell(padded, label, sort, id, false);

const headerLine = (sort: SortState | undefined, w: number): string =>
  [cell(sort, "repo", "repo".padEnd(12), "repo"), cell(sort, "command", "command".padEnd(w), "command"), cell(sort, "runs", "runs".padStart(5), "runs"), cell(sort, "timeout", "timeout".padStart(7), "timeout"), cell(sort, "stall", "stall".padStart(5), "stall"), cell(sort, "gave up", "gave up".padStart(7), "gaveup"), cell(sort, "hit%", "hit%".padStart(5), "hit"), cell(sort, "limit", "limit".padStart(6), "limit"), cell(sort, "slowest ok", "slowest ok".padStart(10), "slowest"), cell(sort, "last", "last".padStart(5), "last")].join(" ");

/** The list rows, padded with blank rows to `body` (the first says why when the list is empty). */
function listBody(list: readonly TimeoutRow[], cursor: ListCursor, body: number, inner: number): string[] {
  const rows: string[] = [];
  const visible = list.slice(cursor.offset, cursor.offset + body);

  for (const [i, r] of visible.entries()) {
    const text = fit(line(r, inner), inner);
    rows.push(boxRow(cursor.offset + i === cursor.selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no check runs yet in this window", inner)) : fit("", inner)));

  return rows;
}

/** What a rule for a command that keeps timing out would look like, with room over the slowest run seen. */
export const suggestedRule = (match: string, slowestSeconds: number): string => {
  const seconds = Math.max(30, Math.ceil((slowestSeconds * 1.5) / 30) * 30);

  return `check-queue: { timeout-rules: [{ match: ${JSON.stringify(match)}, seconds: ${seconds} }] }`;
};

/** The rule to raise for the selected row, when it hit its time limit. */
const suggestionFor = (r: TimeoutRow | undefined): string => (r && r.timedOut > 0 ? suggestedRule(r.command, Math.max(r.limitS ?? 0, (r.slowestPassMs ?? 0) / 1_000)) : "");

/** The timeouts view as screen rows; the selected row's suggested rule shows below. */
export function renderTimeouts(list: readonly TimeoutRow[], cursor: ListCursor, frame: ViewFrame): string[] {
  const { width, sort, message = "" } = frame;
  const inner = width - 4;
  const body = Math.max(1, frame.height - VIEW_CHROME);
  const header = headerLine(sort, cmdWidthOf(inner));
  const title = `Check timeouts and push back · ${frame.windowLabel} · ${sortTitle(sort, TIMEOUT_COLUMNS) || "default order"}`;
  const r = list[cursor.selected];
  const total = list.reduce((n, x) => n + x.runs, 0);
  const stopped = list.reduce((n, x) => n + x.stopped, 0);
  const suggest = suggestionFor(r);
  const legend = `${legendOf(Keyset.perfTimeouts, { [Action.Sort]: "order", [Action.Refresh]: "reload" })}   w window`;

  return [
    boxTop(title, width),
    boxRow(dim(fit(header, inner))),
    ...listBody(list, cursor, body, inner),
    boxRow(fit("timeout = hit the time limit (exit 124, not a pass); stall = no CPU (137); gave up = no queue turn within wait-seconds (75)", inner)),
    boxRow(fit(r ? `p95 run ${secs(r.p95RunMs)}, ${r.passed} passed, ${r.failed} failed, ${r.killed} killed` : "", inner)),
    boxRow(fit(suggest ? `raise it (root config.yml): ${suggest}` : "", inner)),
    boxRow(message ? bold(fit(message, inner)) : dim(fit(legend, inner))),
    boxBottom(width, `${list.length} command${list.length === 1 ? "" : "s"}, ${stopped} of ${total} runs stopped`),
  ];
}
