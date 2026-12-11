import { describe, expect, test } from "bun:test";
import type { HistoryRecord, ReviewerTally, ReviewRecord } from "../src/history";
import { changedRanges, INFER_MAX_AGE_MS, inferOutcomes, pendingFindings, previousPanel } from "../src/review-infer";

const NOW_MS = 1_000_000_000;

const tally = (findings: NonNullable<ReviewerTally["findings"]>): ReviewerTally => ({ name: "security", inScope: true, found: { changeRequested: 0, nit: 0, future: 0 }, kept: { changeRequested: 0, nit: 0, future: 0 }, status: "ok", findings });

const finding = (id: string, file: string, line: number, outcome: "open" | "duplicate" = "open", severity = "change-requested") => ({ id, severity, category: "c", file, line, summary: "s", outcome });

const panel = (over: Partial<ReviewRecord> = {}): ReviewRecord => ({ kind: "review", at: NOW_MS - 1000, own: true, run: "r1", tree: "t1", repo: "repo", branch: "b", status: "ok", skipped: [], reviewers: [tally([finding("f1", "a.ts", 10), finding("f2", "a.ts", 80), finding("f3", "b.ts", 5, "duplicate")])], ...over });

const CURRENT = { run: "r2", tree: "t2", repo: "repo", branch: "b" };

describe("previousPanel", () => {
  test("picks the newest own panel of the same repo and branch on another tree", () => {
    const older = panel({ at: NOW_MS - 5000, run: "r0" });
    expect(previousPanel([older, panel()], CURRENT, NOW_MS)?.run).toBe("r1");
  });

  test("skips someone else's code, the same run or tree, another branch, a reused mark and an old panel", () => {
    expect(previousPanel([panel({ own: false })], CURRENT, NOW_MS)).toBeUndefined();
    expect(previousPanel([panel({ run: "r2" })], CURRENT, NOW_MS)).toBeUndefined();
    expect(previousPanel([panel({ tree: "t2" })], CURRENT, NOW_MS)).toBeUndefined();
    expect(previousPanel([panel({ branch: "other" })], CURRENT, NOW_MS)).toBeUndefined();
    expect(previousPanel([panel({ status: "mark-reused" })], CURRENT, NOW_MS)).toBeUndefined();
    expect(previousPanel([panel({ at: NOW_MS - INFER_MAX_AGE_MS - 1 })], CURRENT, NOW_MS)).toBeUndefined();
  });
});

describe("pendingFindings", () => {
  test("open findings with no outcome recorded for their run", () => {
    const records: HistoryRecord[] = [panel(), { kind: "review-outcome", at: NOW_MS, run: "r1", outcomes: [{ id: "f1", outcome: "skipped" }] }, { kind: "review-outcome", at: NOW_MS, run: "other", outcomes: [{ id: "f2", outcome: "fixed" }] }];
    expect(pendingFindings(panel(), records).map((f) => f.id)).toEqual(["f2"]);
  });

  test("leaves nits and future findings undecided, since apply never fixes them on their own", () => {
    const mixed = panel({ reviewers: [tally([finding("n1", "a.ts", 10, "open", "nit"), finding("u1", "a.ts", 20, "open", "future"), finding("c1", "a.ts", 30)])] });
    expect(pendingFindings(mixed, [mixed]).map((f) => f.id)).toEqual(["c1"]);
  });
});

describe("changedRanges", () => {
  test("reads the old side of each hunk per file, a pure insertion as one line", () => {
    const diff = [
      "diff --git a/a.ts b/a.ts",
      "--- a/a.ts",
      "+++ b/a.ts",
      "@@ -9,2 +9,3 @@",
      "--- a removed line that looks like a header",
      "@@ -40,0 +42 @@",
      "diff --git a/new.ts b/new.ts",
      "--- /dev/null",
      "+++ b/new.ts",
      "@@ -0,0 +1 @@",
    ].join("\n");

    expect([...changedRanges(diff)]).toEqual([["a.ts", [{ start: 9, end: 10 }, { start: 40, end: 40 }]]]);
  });
});

describe("changedRanges paths", () => {
  test("decodes a git-quoted path and keeps a trailing space", () => {
    const quoted = changedRanges(["diff --git \"a/caf\\303\\251.ts\" \"b/caf\\303\\251.ts\"", '--- "a/caf\\303\\251.ts"', '+++ "b/caf\\303\\251.ts"', "@@ -3 +3 @@"].join("\n"));
    expect([...quoted.keys()]).toEqual(["café.ts"]);
    const spaced = changedRanges(["diff --git a/x.ts  b/x.ts ", "--- a/x.ts \t", "+++ b/x.ts \t", "@@ -1 +1 @@"].join("\n"));
    expect([...spaced.keys()]).toEqual(["x.ts "]);
  });
});

describe("inferOutcomes", () => {
  test("fixed where the lines changed within the window, skipped elsewhere", () => {
    const ranges = changedRanges(["diff --git a/a.ts b/a.ts", "--- a/a.ts", "+++ b/a.ts", "@@ -12 +12 @@"].join("\n"));
    const pending = [{ id: "near", file: "a.ts", line: 10 }, { id: "far", file: "a.ts", line: 80 }, { id: "other", file: "b.ts", line: 12 }];
    expect(inferOutcomes(pending, ranges)).toEqual({ fixed: ["near"], skipped: ["far", "other"] });
    expect(inferOutcomes([], ranges)).toEqual({ fixed: [], skipped: [] });
  });
});
