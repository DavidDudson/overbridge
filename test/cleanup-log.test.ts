import { describe, expect, test } from "bun:test";
import { appendCleanup, CleanupCause, CLEANUP_LOG_LIMIT, CleanupOutcome, type CleanupRecord, FinishedAs, finishedAs, PrFate, prFateOf, RECENTLY_FINISHED_MAX, recentlyFinished, withFacts } from "../src/cleanup-log";
import { Stage } from "../src/progress";

const MINUTE_MS = 60_000;
const NOW_MS = Date.parse("2026-11-10T12:00:00Z");

const record = (ws: string, agoMs = MINUTE_MS, outcome: CleanupOutcome = CleanupOutcome.Removed, cause: CleanupCause = CleanupCause.Cleanup): CleanupRecord => ({
  ws,
  label: `#${ws} fix the thing`,
  atMs: NOW_MS - agoMs,
  outcome,
  cause,
});

describe("appendCleanup", () => {
  test("keeps the newest records only", () => {
    const log = Array.from({ length: CLEANUP_LOG_LIMIT }, (_, i) => record(String(i)));
    const out = appendCleanup(log, record("new"));
    expect(out).toHaveLength(CLEANUP_LOG_LIMIT);
    expect(out[0]!.ws).toBe("1");
    expect(out.at(-1)!.ws).toBe("new");
  });
});

describe("finishedAs", () => {
  const removed = (cause: CleanupCause, stage?: Stage, pr?: PrFate): CleanupRecord => withFacts(record("w", MINUTE_MS, CleanupOutcome.Removed, cause), { stage, pr });

  test.each(Object.values(CleanupCause))("cause %s with a merged stage is merged", (cause) => {
    expect(finishedAs(removed(cause, Stage.Merged))).toBe(FinishedAs.Merged);
  });

  test("the merged-PR sweep is merged even without a stage", () => {
    expect(finishedAs(removed(CleanupCause.Merged))).toBe(FinishedAs.Merged);
  });

  test("a merged PR in the top cache is merged even when the stage lagged behind", () => {
    expect(finishedAs(removed(CleanupCause.Watching, Stage.Ci, PrFate.Merged))).toBe(FinishedAs.Merged);
  });

  test("an open PR in the top cache is open even when the stage is a local one", () => {
    expect(finishedAs(removed(CleanupCause.Cleanup, Stage.Check, PrFate.Open))).toBe(FinishedAs.PrOpen);
  });

  test.each([Stage.Plan, Stage.Implement, Stage.Check, Stage.CheckFix, Stage.Review, Stage.ReviewFix])("local stage %s is abandoned", (stage) => {
    expect(finishedAs(removed(CleanupCause.Kill, stage))).toBe(FinishedAs.Abandoned);
  });

  test.each([Stage.Pr, Stage.Ci, Stage.CiFix, Stage.AiReview, Stage.AiFix, Stage.HumanReview, Stage.HumanFix, Stage.SyncMain, Stage.Mergeable])("stage %s left a PR open", (stage) => {
    expect(finishedAs(removed(CleanupCause.Kill, stage))).toBe(FinishedAs.PrOpen);
  });

  test("no recorded stage is unknown", () => {
    expect(finishedAs(removed(CleanupCause.SessionEnded))).toBe(FinishedAs.Unknown);
  });

  test("a stage this build does not know counts as none", () => {
    const foreign: CleanupRecord = JSON.parse(JSON.stringify({ ...removed(CleanupCause.Kill), stage: "future-stage" }));
    expect(finishedAs(foreign)).toBe(FinishedAs.Unknown);
  });
});

describe("prFateOf", () => {
  test.each([
    [{ merged: { app: "abc" }, prsOpen: true }, PrFate.Merged],
    [{ prsOpen: true }, PrFate.Open],
    [{ prsOpen: false }, undefined],
    [{}, undefined],
  ] as const)("%o is %s", (cache, fate) => {
    expect(prFateOf(cache)).toBe(fate);
  });
});

describe("recentlyFinished", () => {
  test("lists newest first, one row per workspace, its latest removal", () => {
    const log = [record("a", 3 * MINUTE_MS), record("b", 2 * MINUTE_MS), record("a", MINUTE_MS)];
    const out = recentlyFinished(log, new Set());
    expect(out.map((r) => [r.ws, r.atMs])).toEqual([["a", NOW_MS - MINUTE_MS], ["b", NOW_MS - 2 * MINUTE_MS]]);
  });

  test("leaves out failed removals", () => {
    expect(recentlyFinished([record("a", 2 * MINUTE_MS), record("a", MINUTE_MS, CleanupOutcome.Failed), record("b", MINUTE_MS, CleanupOutcome.Failed)], new Set()).map((r) => [r.ws, r.outcome])).toEqual([["a", CleanupOutcome.Removed]]);
  });

  test("skips a workspace that is live again", () => {
    expect(recentlyFinished([record("a"), record("b")], new Set(["a"])).map((r) => r.ws)).toEqual(["b"]);
  });

  test("keeps at most RECENTLY_FINISHED_MAX rows", () => {
    const log = Array.from({ length: RECENTLY_FINISHED_MAX + 3 }, (_, i) => record(String(i), (100 - i) * MINUTE_MS));
    const out = recentlyFinished(log, new Set());
    expect(out).toHaveLength(RECENTLY_FINISHED_MAX);
    expect(out[0]!.ws).toBe(String(RECENTLY_FINISHED_MAX + 2));
  });

  test("an empty log lists nothing", () => {
    expect(recentlyFinished([], new Set())).toEqual([]);
  });
});
