import { describe, expect, test } from "bun:test";
import type { ReviewerTally, ReviewRecord } from "../src/history";
import { reviewStats } from "../src/review-stats";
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

describe("the second-generation record", () => {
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
