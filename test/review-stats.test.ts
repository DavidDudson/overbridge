import { describe, expect, test } from "bun:test";
import type { ReviewerTally, ReviewRecord } from "../src/history";
import { panelStatus, renderReviewStats, reviewRecord, reviewStats } from "../src/review-stats";
import { fileStore } from "../src/history";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const tally = (name: string, cr = 0, nit = 0, keptNit = nit): ReviewerTally => ({
  name,
  inScope: true,
  found: { changeRequested: cr, nit, future: 0 },
  kept: { changeRequested: cr, nit: keptNit, future: 0 },
});

const panel = (at: number, tree: string, reviewers: ReviewerTally[], skipped: string[] = []): ReviewRecord => ({ kind: "review", at, repo: "app", tree, own: true, reviewers, skipped });

describe("reviewRecord", () => {
  test("keeps the plan's branch, head, tree, PR and size, and leaves out what it lacks", () => {
    const plan = { scope: { branch: "feat/x", head: "abc", tree: "t1" }, size: { lines: 12 }, pr: { number: 7 }, skipped: [{ name: "shell" }] };
    expect(reviewRecord(plan, [tally("ui")], { own: true, at: 5, repo: "app" })).toEqual({ kind: "review", at: 5, own: true, reviewers: [tally("ui")], skipped: ["shell"], repo: "app", branch: "feat/x", head: "abc", tree: "t1", pr: 7, lines: 12, skippedWhy: [{ name: "shell", reason: "" }], status: "ok" });
    expect(reviewRecord(undefined, [], { own: false, at: 5 })).toEqual({ kind: "review", at: 5, own: false, reviewers: [], skipped: [], status: "skipped" });
  });
});

describe("reviewStats", () => {
  test("a rerun on the same tree replaces the earlier panel", () => {
    const stats = reviewStats([panel(1, "t1", [tally("ui", 1)]), panel(2, "t1", [tally("ui"), tally("tests", 0, 2)]), panel(3, "t2", [tally("ui")], ["tests"])]);
    expect(stats.panels).toBe(2);
    expect(stats.meanPanelSize).toBe(1.5);
    expect(stats.rows).toEqual([
      { name: "ui", runs: 2, inScopeRuns: 2, hits: 0, found: { changeRequested: 0, nit: 0, future: 0 }, kept: { changeRequested: 0, nit: 0, future: 0 }, skipped: 0, failed: 0 },
      { name: "tests", runs: 1, inScopeRuns: 1, hits: 1, found: { changeRequested: 0, nit: 2, future: 0 }, kept: { changeRequested: 0, nit: 2, future: 0 }, skipped: 1, failed: 0 },
    ]);
  });

  test("the newest record per tree wins whatever order the workspaces are read in", () => {
    const stats = reviewStats([panel(2, "t1", [tally("ui", 0, 1)]), panel(1, "t1", [tally("ui", 3)])]);
    expect(stats.rows[0]?.found).toEqual({ changeRequested: 0, nit: 1, future: 0 });
  });

  test("records without a tree are each their own panel", () => {
    const loose: ReviewRecord = { kind: "review", at: 1, own: true, reviewers: [tally("ui")], skipped: [] };
    expect(reviewStats([loose, { ...loose, at: 2 }]).panels).toBe(2);
  });
});

describe("the history store", () => {
  test("keeps a review record and reads it back", () => {
    const store = fileStore(mkdtempSync(join(tmpdir(), "review-hist-")));
    const record = panel(5, "t1", [tally("ui", 1)], ["shell"]);
    store.append("ws1", record);
    expect(store.read("ws1")).toEqual([record]);
  });
});

describe("renderReviewStats", () => {
  test("a table with hit rate and kept findings", () => {
    const text = renderReviewStats(reviewStats([panel(1, "t1", [tally("readability", 1, 3, 1), tally("ui")])]), 30);
    expect(text).toContain("1 panels in the last 30 days, 2.0 reviewers per panel on average.");
    expect(text).toMatch(/readability\s+1\s+0\s+0\s+100%\s+1\s+3\s+0\s+2/);
    expect(text).toMatch(/ui\s+1\s+0\s+0\s+0%/);
  });

  test("says so when there is nothing", () => {
    expect(renderReviewStats(reviewStats([]), 7)).toBe("No mob-review panels recorded in the last 7 days.");
  });
});

describe("the second-generation record", () => {
  const plan = { scope: { branch: "feat/x", head: "abcdef123", tree: "t1", base: "origin/main" }, trigger: "ship-pr" as const, startedAt: 1000, codeReview: true, panel: "guards", skipped: [{ name: "shell", reason: "no shell files" }] };

  test("keeps the run id, trigger, base, wall time, skip reasons and the built-in review", () => {
    const r = reviewRecord(plan, [tally("ui")], { own: true, at: 4000, repo: "app" });
    expect(r).toMatchObject({ base: "origin/main", trigger: "ship-pr", startedAt: 1000, wallMs: 3000, codeReview: true, panel: "guards", skippedWhy: [{ name: "shell", reason: "no shell files" }], status: "ok" });
    expect(r.run).toBe(`${(1000).toString(36)}-abcdef1`);
  });

  test("a panel whose reviewers all failed is failed; one clean reviewer keeps it ok", () => {
    const failed = (name: string): ReviewerTally => ({ ...tally(name), status: "failed" });
    expect(panelStatus([failed("a"), failed("b")])).toBe("failed");
    expect(panelStatus([failed("a"), tally("b")])).toBe("ok");
    expect(panelStatus([{ ...tally("a"), status: "skipped" }])).toBe("ok");
  });

  test("a mark-reused or skipped record is no panel, and does not replace the real one on the same tree", () => {
    const real = panel(1, "t1", [tally("ui", 1)]);
    const reused: ReviewRecord = { ...panel(2, "t1", []), status: "mark-reused" };
    const stats = reviewStats([real, reused]);
    expect(stats.panels).toBe(1);
    expect(stats.reused).toBe(1);
    expect(stats.rows[0]?.found.changeRequested).toBe(1);
  });

  test("a failed or timed-out reviewer counts as failed, not as a clean run", () => {
    const stats = reviewStats([panel(1, "t1", [{ ...tally("ui"), status: "timed-out" }, tally("tests")])]);
    expect(stats.rows.find((r) => r.name === "ui")).toMatchObject({ runs: 0, failed: 1 });
    expect(stats.failedPanels).toBe(0);
  });
});
