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

/** The ids of the findings a panel reports as still open. */
export const openIds = (panel: Pick<ReviewRecord, "reviewers">): ReadonlySet<string> => new Set(panel.reviewers.flatMap((t) => (t.findings ?? []).filter((f) => f.outcome === "open").map((f) => f.id)));

export function pendingFindings(panel: ReviewRecord, records: readonly HistoryRecord[]): PendingFinding[] {
  const decided = new Set(records.flatMap((r) => (r.kind === "review-outcome" && r.run === panel.run ? r.outcomes.map((o) => o.id) : [])));

  return panel.reviewers.flatMap((t) => (t.findings ?? []).filter((f) => f.outcome === "open" && f.severity === Severity.ChangeRequested && !decided.has(f.id)).map((f) => ({ id: f.id, file: f.file, line: f.line })));
}

const HUNK_RE = /^@@ -(\d+)(?:,(\d+))? \+\d+(?:,\d+)? @@/;

/** Git quotes a path with special characters in C style: \" \\ \n \t and octal bytes for non-ASCII. */
function unquotePath(quoted: string): string {
  const bytes: number[] = [];
  const body = quoted.slice(1, quoted.endsWith('"') ? -1 : undefined);
  const simple = new Map([["n", 10], ["t", 9], ["r", 13], ["a", 7], ["b", 8], ["f", 12], ["v", 11], ['"', 34], ["\\", 92]]);

  for (let i = 0; i < body.length; i++) {
    const c = body.charAt(i);
    const octal = /^[0-7]{3}/.exec(body.slice(i + 1));

    if (c !== "\\") {
      bytes.push(...Buffer.from(c));
    } else if (octal) {
      bytes.push(Number.parseInt(octal[0], 8));
      i += 3;
    } else {
      bytes.push(simple.get(body.charAt(i + 1)) ?? 92);
      i += 1;
    }
  }

  return Buffer.from(bytes).toString("utf8");
}

const oldPath = (line: string): string | undefined => {
  const raw = line.slice("--- ".length).replace(/\r?$/, "");
  // git ends the name of a path with a space in it with a tab; that tab, and nothing else, is not part of the name
  const path = raw.startsWith('"') ? unquotePath(raw) : raw.replace(/\t$/, "");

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
