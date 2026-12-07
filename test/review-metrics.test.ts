import { describe, expect, test } from "bun:test";
import type { FindingRecord, ReviewerTally, ReviewRecord } from "../src/history";
import { dropCandidates, latestPanels, NEVER_MIN_RUNS, percentile, renderMetrics, reviewerMetrics, statsReport, type WsReview } from "../src/review-metrics";

const sev = (cr = 0, nit = 0, future = 0) => ({ changeRequested: cr, nit, future });
const finding = (outcome: FindingRecord["outcome"], id = "x"): FindingRecord => ({ id, severity: "nit", category: "c", file: "f", line: 1, summary: "s", outcome });
const tally = (name: string, o: Partial<ReviewerTally> = {}): ReviewerTally => ({ name, inScope: true, found: sev(), kept: sev(), status: "ok", ...o });
const rec = (at: number, reviewers: ReviewerTally[], o: Partial<ReviewRecord> = {}): WsReview => ({ ws: "w", record: { kind: "review", at, repo: "app", tree: `t${at}`, own: true, reviewers, skipped: [], status: "ok", ...o } });

describe("percentile", () => {
  test("nearest rank, any order", () => {
    expect(percentile([], 50)).toBeUndefined();
    expect(percentile([5, 1, 3], 50)).toBe(3);
    expect(percentile([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 95)).toBe(10);
    expect(percentile([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 50)).toBe(5);
    expect(percentile([7], 95)).toBe(7);
  });
});

describe("latestPanels", () => {
  test("filters by window, repo and workspace, and drops reused runs", () => {
    const all = [rec(1, [tally("a")]), rec(100, [tally("a")]), { ...rec(101, [tally("a")]), ws: "other" }, rec(102, [tally("a")], { repo: "lib" }), rec(103, [], { status: "mark-reused" })];
    expect(latestPanels(all, { since: 50 })).toHaveLength(3);
    expect(latestPanels(all, { since: 50, repo: "app" })).toHaveLength(2);
    expect(latestPanels(all, { since: 50, repo: "app", ws: "w" })).toHaveLength(1);
  });
});

describe("reviewerMetrics", () => {
  test("durations: total, median and p95 over timed runs only", () => {
    const rows = reviewerMetrics([1, 2, 3, 4].map((i) => rec(i, [tally("sec", { ms: i * 60_000 }), tally("untimed")])));
    const sec = rows.find((r) => r.name === "sec");
    expect(sec).toMatchObject({ runs: 4, totalMs: 600_000, medianMs: 120_000, p95Ms: 240_000 });
    expect(rows.find((r) => r.name === "untimed")?.medianMs).toBeUndefined();
  });

  test("findings per run, hit rate and severity; failed and skipped runs are not runs", () => {
    const rows = reviewerMetrics([rec(1, [tally("a", { found: sev(1, 2), kept: sev(1, 1) })]), rec(2, [tally("a")]), rec(3, [tally("a", { status: "failed" })]), rec(4, [tally("a", { inScope: false, status: "skipped" })], { skipped: ["a"] })]);
    expect(rows[0]).toMatchObject({ name: "a", runs: 2, failed: 1, skipped: 1, foundTotal: 3, perRun: 1.5, hitRate: 0.5, kept: 2 });
    expect(rows[0]?.found).toEqual(sev(1, 2));
    expect(rows[0]?.skippedRate).toBeCloseTo(0.25);
  });

  test("a persona the plan left out counts as skipped by its guard", () => {
    const rows = reviewerMetrics([rec(1, [tally("a")], { skipped: ["shell"] }), rec(2, [tally("a")], { skipped: ["shell"] })]);
    expect(rows.find((r) => r.name === "shell")).toMatchObject({ runs: 0, skipped: 2, skippedRate: 1 });
  });

  test("fixed and duplicate rates come from the outcomes; useful leaves out drops, skips and contradictions", () => {
    const findings = [finding("fixed", "1"), finding("fixed", "2"), finding("duplicate", "3"), finding("copilot-duplicate", "4"), finding("skipped", "5"), finding("contradicted", "6"), finding("open", "7"), finding("style-dropped", "8")];
    const [row] = reviewerMetrics([rec(1, [tally("a", { found: sev(0, 8), kept: sev(0, 4), ms: 120_000, costUsd: 0.5, findings })])]);
    expect(row).toMatchObject({ fixedRate: 0.25, duplicateRate: 0.375, useful: 3, usefulPerMin: 1.5, usefulPerUsd: 6, costUsd: 0.5 });
  });

  test("records without outcomes leave the rates out and fall back to kept counts", () => {
    const [row] = reviewerMetrics([rec(1, [tally("old", { found: sev(0, 3), kept: sev(0, 2) })])]);
    expect(row?.fixedRate).toBeUndefined();
    expect(row?.duplicateRate).toBeUndefined();
    expect(row?.useful).toBe(2);
  });

  test("ranks by useful findings per minute, untimed last", () => {
    const rows = reviewerMetrics([rec(1, [tally("slow", { found: sev(0, 1), kept: sev(0, 1), ms: 600_000 }), tally("fast", { found: sev(0, 1), kept: sev(0, 1), ms: 60_000 }), tally("untimed", { found: sev(0, 9), kept: sev(0, 9) })])]);
    expect(rows.map((r) => r.name)).toEqual(["fast", "slow", "untimed"]);
  });

  test("never-finds and only-duplicates need enough runs; code-review is a reviewer like the rest", () => {
    const runs = Array.from({ length: NEVER_MIN_RUNS }, (_, i) => i + 1);
    const panels = runs.map((i) => rec(i, [tally("quiet"), tally("echo", { found: sev(0, 1), kept: sev(), findings: [finding("duplicate")] }), tally("code-review", { effort: "medium", found: sev(1), kept: sev(1), findings: [finding("open")] })]));
    const rows = reviewerMetrics(panels);
    expect(rows.find((r) => r.name === "quiet")?.verdict).toBe("never-finds");
    expect(rows.find((r) => r.name === "echo")?.verdict).toBe("only-duplicates");
    expect(rows.find((r) => r.name === "code-review")?.verdict).toBeUndefined();
    expect(dropCandidates(rows).map((r) => r.name).toSorted()).toEqual(["echo", "quiet"]);
    expect(reviewerMetrics(panels.slice(1)).every((r) => r.verdict === undefined)).toBe(true);
  });
});

describe("statsReport", () => {
  const all = [1, 2, 3, 4, 5].map((i) => rec(i * 10, [tally("quiet", { ms: 1000 }), tally("code-review", { effort: "medium", found: sev(1), kept: sev(1), ms: 90_000 })]));

  test("json has the reviewers, the drop list and the panel counts", () => {
    const j = JSON.parse(statsReport(all, 30, {}, true));
    expect(j).toMatchObject({ days: 30, panels: 5, drop: ["quiet"] });
    expect(j.reviewers.map((r: { name: string }) => r.name)).toContain("code-review");
  });

  test("text has a header, a table and the drop candidates", () => {
    const text = statsReport(all, 30);
    expect(text).toContain("5 panels in the last 30 days");
    expect(text).toContain("Useful/min");
    expect(text).toContain("quiet: found nothing in 5 runs");
    expect(renderMetrics([]).length).toBe(1);
  });

  test("says so with nothing in the filter", () => {
    expect(statsReport(all, 7, { repo: "nope" })).toBe("No mob-review panels recorded in the last 7 days.");
  });
});
