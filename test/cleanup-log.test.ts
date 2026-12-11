import { describe, expect, test } from "bun:test";
import { appendCleanup, CleanupCause, CLEANUP_LOG_LIMIT, CleanupOutcome, type CleanupRecord, FinishedAs, finishedAs, finishedText, RECENTLY_FINISHED_MAX, recentlyFinished } from "../src/cleanup-log";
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
  const removed = (cause: CleanupCause, stage?: Stage): CleanupRecord => {
    const r = record("w", MINUTE_MS, CleanupOutcome.Removed, cause);

    return stage === undefined ? r : { ...r, stage };
  };

  test("a failed removal is failed whatever the stage", () => {
    expect(finishedAs({ ...removed(CleanupCause.Merged, Stage.Merged), outcome: CleanupOutcome.Failed })).toBe(FinishedAs.Failed);
  });

  test.each(Object.values(CleanupCause))("cause %s with a merged stage is merged", (cause) => {
    expect(finishedAs(removed(cause, Stage.Merged))).toBe(FinishedAs.Merged);
  });

  test("the merged-PR sweep is merged even without a stage", () => {
    expect(finishedAs(removed(CleanupCause.Merged))).toBe(FinishedAs.Merged);
  });

  test.each([Stage.Plan, Stage.Implement, Stage.Check, Stage.CheckFix, Stage.Review, Stage.ReviewFix])("local stage %s is abandoned", (stage) => {
    expect(finishedAs(removed(CleanupCause.Kill, stage))).toBe(FinishedAs.Abandoned);
  });

  test.each([Stage.Pr, Stage.Ci, Stage.CiFix, Stage.AiReview, Stage.AiFix, Stage.HumanReview, Stage.HumanFix, Stage.SyncMain, Stage.Mergeable])("stage %s left a PR open", (stage) => {
    expect(finishedAs(removed(CleanupCause.Cleanup, stage))).toBe(FinishedAs.PrOpen);
  });

  test("no recorded stage is unknown", () => {
    expect(finishedAs(removed(CleanupCause.SessionEnded))).toBe(FinishedAs.Unknown);
  });
});

describe("finishedText", () => {
  test("names the stage for an open PR or abandoned work, the cause when no stage was recorded", () => {
    expect(finishedText({ outcome: CleanupOutcome.Removed, cause: CleanupCause.Cleanup, stage: Stage.Ci })).toBe("PR open · CI");
    expect(finishedText({ outcome: CleanupOutcome.Removed, cause: CleanupCause.Kill, stage: Stage.Implement })).toBe("abandoned · implement");
    expect(finishedText({ outcome: CleanupOutcome.Removed, cause: CleanupCause.Merged })).toBe("merged");
    expect(finishedText({ outcome: CleanupOutcome.Failed, cause: CleanupCause.Kill })).toBe("removal failed");
    expect(finishedText({ outcome: CleanupOutcome.Removed, cause: CleanupCause.SessionEnded })).toBe(CleanupCause.SessionEnded);
  });
});

describe("recentlyFinished", () => {
  test("lists newest first, one row per workspace, its latest record", () => {
    const log = [record("a", 3 * MINUTE_MS, CleanupOutcome.Failed), record("b", 2 * MINUTE_MS), record("a", MINUTE_MS)];
    const out = recentlyFinished(log, new Set());
    expect(out.map((r) => [r.ws, r.outcome])).toEqual([["a", CleanupOutcome.Removed], ["b", CleanupOutcome.Removed]]);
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
