import type { HistoryRecord, ReviewRecord } from "./history";
import { LINE_WINDOW, Severity } from "./review-aggregate";
import type { OutcomeSets } from "./review-summary";
import { ranPanel } from "./review-stats";

export const INFER_MAX_AGE_MS = 3 * 24 * 60 * 60 * 1000;

export interface LineRange {
  start: number;
  end: number;
}

export interface CurrentPanel {
  run: string;
  tree: string;
  repo?: string;
  branch?: string;
}

export interface PendingFinding {
  id: string;
  file: string;
  line: number;
}

export function previousPanel(records: readonly HistoryRecord[], current: CurrentPanel, nowMs: number): ReviewRecord | undefined {
  return records
    .filter((r): r is ReviewRecord => r.kind === "review")
    .filter((r) => ranPanel(r) && r.own && r.run !== undefined && r.run !== current.run && r.tree !== undefined && r.tree !== current.tree)
    .filter((r) => r.repo === current.repo && r.branch === current.branch && nowMs - r.at <= INFER_MAX_AGE_MS)
    .toSorted((a, b) => a.at - b.at)
    .at(-1);
}

export function pendingFindings(panel: ReviewRecord, records: readonly HistoryRecord[]): PendingFinding[] {
  const decided = new Set(records.flatMap((r) => (r.kind === "review-outcome" && r.run === panel.run ? r.outcomes.map((o) => o.id) : [])));

  return panel.reviewers.flatMap((t) => (t.findings ?? []).filter((f) => f.outcome === "open" && f.severity === Severity.ChangeRequested && !decided.has(f.id)).map((f) => ({ id: f.id, file: f.file, line: f.line })));
}

const HUNK_RE = /^@@ -(\d+)(?:,(\d+))? \+\d+(?:,\d+)? @@/;

const oldPath = (line: string): string | undefined => {
  const path = line.slice("--- ".length).trim();

  if (path === "/dev/null") {
    return undefined;
  }

  return path.startsWith("a/") ? path.slice(2) : path;
};

export function changedRanges(diff: string): ReadonlyMap<string, readonly LineRange[]> {
  const step = (acc: { file: string | undefined; header: boolean; ranges: Map<string, LineRange[]> }, line: string) => {
    if (line.startsWith("diff --git ")) {
      return { ...acc, file: undefined, header: true };
    }

    if (acc.header && line.startsWith("--- ")) {
      return { ...acc, file: oldPath(line) };
    }

    const hunk = HUNK_RE.exec(line);

    if (!hunk || acc.file === undefined) {
      return acc;
    }

    const start = Number(hunk[1]);
    const count = hunk[2] === undefined ? 1 : Number(hunk[2]);
    const range = { start, end: start + Math.max(count, 1) - 1 };

    return { ...acc, header: false, ranges: new Map(acc.ranges).set(acc.file, [...(acc.ranges.get(acc.file) ?? []), range]) };
  };

  return diff.split("\n").reduce(step, { file: undefined, header: false, ranges: new Map<string, LineRange[]>() }).ranges;
}

const touches = (ranges: readonly LineRange[], line: number) => ranges.some((r) => r.start - LINE_WINDOW <= line && line <= r.end + LINE_WINDOW);

export function inferOutcomes(pending: readonly PendingFinding[], ranges: ReadonlyMap<string, readonly LineRange[]>): Required<Pick<OutcomeSets, "fixed" | "skipped">> {
  const fixed = pending.filter((f) => touches(ranges.get(f.file) ?? [], f.line));

  return { fixed: fixed.map((f) => f.id), skipped: pending.flatMap((f) => (fixed.includes(f) ? [] : [f.id])) };
}
