import { describe, expect, test } from "bun:test";
import type { HistoryRecord, ReviewerTally, ReviewRecord } from "../src/history";
import { reviewNote } from "../src/progress";
import { applyOutcomes, panelsOf } from "../src/review-enrich";
import { outcomeRecord } from "../src/review-stats";
import { applicable, nitLines, panelSummary, type SummaryAggregate } from "../src/review-summary";
import { waves } from "../src/review-plan";

const finding = (id: string) => ({ id, severity: "change-requested" as const, category: "bug", file: "a.ts", line: 1, summary: "s", outcome: "open" as const });
const tally = (findings: ReturnType<typeof finding>[]): ReviewerTally => ({ name: "a", inScope: true, found: { changeRequested: 1, nit: 0, future: 0 }, kept: { changeRequested: 1, nit: 0, future: 0 }, status: "ok", findings });
const rec = (run = "r1"): ReviewRecord => ({ kind: "review", at: 100, own: true, run, skipped: [], reviewers: [tally([finding("f1"), finding("f2")])] });

describe("review outcome", () => {
  test("outcomeRecord names known ids and refuses unknown ones", () => {
    const known = new Set(["f1", "f2"]);
    expect(outcomeRecord("r1", known, { fixed: ["f1"], skipped: ["f2"] }, 5).outcomes).toEqual([{ id: "f1", outcome: "fixed" }, { id: "f2", outcome: "skipped" }]);
    expect(() => outcomeRecord("r1", known, { fixed: ["zz"] }, 5)).toThrow("no finding zz");
  });

  test("the newest outcome for an id wins, only for its own run", () => {
    const records: HistoryRecord[] = [
      rec(),
      { kind: "review-outcome", at: 200, run: "r1", outcomes: [{ id: "f1", outcome: "skipped" }] },
      { kind: "review-outcome", at: 300, run: "r1", outcomes: [{ id: "f1", outcome: "fixed" }] },
      { kind: "review-outcome", at: 400, run: "other", outcomes: [{ id: "f2", outcome: "fixed" }] },
    ];

    const out = panelsOf("w", records)[0]?.record.reviewers[0]?.findings?.map((f) => f.outcome);

    expect(out).toEqual(["fixed", "open"]);
    expect(applyOutcomes(rec("r1"), []).reviewers[0]?.findings?.[0]?.outcome).toBe("open");
  });
});

describe("panelSummary", () => {
  const agg: SummaryAggregate = {
    findings: [{ id: "f1", persona: "a", severity: "change-requested", file: "a.ts", line: 3, summary: "x" }],
    tally: [tally([]), { ...tally([]), name: "b", status: "failed" }],
    unparsed: [],
    copilotBodies: 0,
  };

  test("ranks, covers every reviewer and lists exact next steps", () => {
    const s = panelSummary(agg, { dir: "/d", own: true, copilotBodies: 0 });
    expect(s.counts.changeRequested).toBe(1);
    expect(s.failed).toEqual(["b"]);
    expect(s.coverage.map((c) => c.status)).toEqual(["ok", "failed"]);
    expect(s.next.join("\n")).toContain("review outcome /d --fixed");
  });

  const mixed: SummaryAggregate["findings"] = [
    { id: "c1", persona: "security", severity: "change-requested", file: "a.ts", line: 10, summary: "bug", reviewers: ["security", "code-review"] },
    { id: "n1", persona: "readability", severity: "nit", file: "a.ts", line: 12, summary: "name" },
    { id: "n2", persona: "readability", severity: "nit", file: "b.ts", line: 1, summary: "name" },
    { id: "n3", persona: "tests", severity: "nit", file: "a.ts", line: 30, summary: "case" },
    { id: "u1", persona: "structure", severity: "future", file: "c.ts", line: 1, summary: "later" },
  ];

  test("nits leave the ranked rows for one line per reviewer", () => {
    const s = panelSummary({ ...agg, findings: mixed }, { dir: "/d", own: true, copilotBodies: 0 });
    expect(s.top.map((f) => f.id)).toEqual(["c1", "u1"]);
    expect(s.top[0]?.reviewers).toEqual(["security", "code-review"]);
    expect(s.nits).toEqual([{ reviewer: "readability", count: 2, ids: ["n1", "n2"] }, { reviewer: "tests", count: 1, ids: ["n3"] }]);
    expect(s.counts.nit).toBe(3);
    expect(nitLines([])).toEqual([]);
    expect(nitLines([{ id: "m", persona: "tests", severity: "nit", file: "a.ts", line: 1, summary: "x", reviewers: ["tests", "readability"] }])).toEqual([{ reviewer: "tests", count: 1, ids: ["m"] }, { reviewer: "readability", count: 1, ids: ["m"] }]);
  });

  test("a nit is applicable only beside a change request on the same file", () => {
    expect(applicable(mixed)).toEqual(["c1", "n1"]);
    expect(panelSummary({ ...agg, findings: mixed }, { dir: "/d", own: true, copilotBodies: 0 }).apply).toEqual(["c1", "n1"]);
  });

  test("someone else's branch is report only", () => {
    expect(panelSummary(agg, { dir: "/d", own: false, copilotBodies: 0 }).next.join("\n")).toContain("report only");
  });
});

describe("waves", () => {
  test("splits into groups of the size; below 1 is one group", () => {
    expect(waves(["a", "b", "c"], 2)).toEqual([["a", "b"], ["c"]]);
    expect(waves(["a", "b"], 0)).toEqual([["a", "b"]]);
    expect(waves([], 3)).toEqual([]);
  });
});

describe("reviewNote", () => {
  test("one line with count, fixed and age", () => {
    expect(reviewNote({ at: 0, findings: 3, fixed: 2 }, 4 * 60_000)).toBe("last review: 3 findings, 2 fixed, 4m ago");
    expect(reviewNote({ at: 0, findings: 1 }, 3 * 3_600_000)).toBe("last review: 1 finding, 3h ago");
    expect(reviewNote(undefined, 1)).toBe("");
  });
});
