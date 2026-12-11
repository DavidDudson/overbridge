import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmdirSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type CheckRecord, type ClaudeRecord, fileStore, type HistoryRecord, type HistoryStore, type StageRecord, type UsageRecord } from "../src/history";
import { emptySummary, stageTableLines as reportLines, workspaceStages } from "../src/history-report";
import { dashboardLines } from "../src/perf-views";
import { stagesSummaryLine } from "../src/perf-run";
import { Cell, Stage } from "../src/progress";
import { mergeTallies, spanStats, STAGE_ORDER, stageLabel, stageSpans, stageTallies, UNKNOWN_STAGE } from "../src/stage-stats";
import { createStageTracker, recordedStage, stageFile, trackedStage } from "../src/stage-track";
import { stageExportLines } from "../src/stats-export";

const S = 1000;

const stage = (at: number, s: string, from?: string): StageRecord => {
  const r: StageRecord = { kind: "stage", at: at * S, stage: s, cell: Cell.Running };

  if (from) {
    r.from = from;
  }

  return r;
};

const claude = (at: number, event: ClaudeRecord["event"], over: Partial<ClaudeRecord> = {}): ClaudeRecord => ({ kind: "claude", at: at * S, event, ...over });

const usage = (at: number, output: number): UsageRecord => ({
  kind: "usage",
  at: at * S,
  input: 100,
  output,
  cacheCreate: 0,
  cacheCreate1h: 0,
  cacheRead: 0,
  thinking: 0,
  webSearch: 0,
  webFetch: 0,
  calls: 1,
  models: { m: 1 },
  lastContext: 100,
  peakContext: 100,
  sidechainCalls: 0,
});

/** A turn from `start` to `end` seconds with no tools, and its token use. */
const turn = (start: number, end: number, output = 10): HistoryRecord[] => [
  claude(start, "UserPromptSubmit", { session: "s" }),
  claude(end, "Stop", { session: "s" }),
  usage(end, output),
];

const check = (end: number, runSeconds: number, exit = 0): CheckRecord => ({ kind: "check", at: end * S, repo: "app", command: "bun test", group: "test", cls: "test", queuedMs: S, runMs: runSeconds * S, exit });

describe("stageSpans", () => {
  test("records before the first stage are unknown; a repeat starts nothing; the last span runs to now", () => {
    const spans = stageSpans([claude(0, "SessionStart"), stage(10, Stage.Plan), stage(20, Stage.Plan), stage(30, Stage.Implement, Stage.Plan), stage(50, Stage.Plan, Stage.Implement)], 100 * S);
    expect(spans.map((s) => [s.stage, s.start / S, s.end / S, s.entry])).toEqual([
      [UNKNOWN_STAGE, 0, 10, 1],
      [Stage.Plan, 10, 30, 1],
      [Stage.Implement, 30, 50, 1],
      [Stage.Plan, 50, 100, 2],
    ]);
    expect(spans[2]).toMatchObject({ from: Stage.Plan, cell: Cell.Running });
  });
  test("no records, no spans", () => {
    expect(stageSpans([], 1)).toEqual([]);
  });
  test("a merged span ends at the merge, so a finished workspace stops gaining time", () => {
    const spans = stageSpans([stage(0, Stage.Ci), stage(10, Stage.Merged, Stage.Ci)], 1000 * S);
    expect(spans.map((s) => [s.stage, s.start / S, s.end / S])).toEqual([
      [Stage.Ci, 0, 10],
      [Stage.Merged, 10, 10],
    ]);
    expect(stageSpans([stage(10, Stage.Merged), stage(100, Stage.Plan)], 200 * S)[0]).toMatchObject({ stage: Stage.Merged, end: 10 * S });
  });
  test("the unknown span starts where the first check's run started", () => {
    const [first] = spanStats([check(10, 5), stage(20, Stage.Plan)], 30 * S);
    expect(first).toMatchObject({ span: { stage: UNKNOWN_STAGE, start: 5 * S }, stats: { checks: 1 } });
  });
});

describe("spanStats and tallies", () => {
  const records: HistoryRecord[] = [stage(0, Stage.Implement), ...turn(5, 25), check(40, 10, 1), stage(60, Stage.CheckFix, Stage.Implement), ...turn(65, 75, 30), check(90, 5)];

  test("turns, tokens and checks count against the stage they started in, and the rest is waiting", () => {
    const [impl, fix] = spanStats(records, 100 * S);
    expect(impl!.stats).toMatchObject({ wallMs: 60 * S, turns: 1, turnMs: 20 * S, outputTokens: 10, checks: 1, checkFailures: 1, checkRunMs: 10 * S, checkQueueMs: S, externalWaitMs: 40 * S });
    expect(fix!.stats).toMatchObject({ wallMs: 40 * S, turns: 1, outputTokens: 30, checks: 1, checkFailures: 0 });
  });
  test("the window cuts a span that began before it, and keeps its stage", () => {
    const [only] = spanStats(records, 100 * S, 70 * S);
    expect(only).toMatchObject({ span: { stage: Stage.CheckFix, start: 70 * S }, stats: { wallMs: 30 * S, turns: 0, checks: 1 } });
  });
  test("tallies add each stage's spans and count re-entries", () => {
    const again = [...records, stage(100, Stage.Implement, Stage.CheckFix)];
    const tallies = stageTallies(spanStats(again, 110 * S));
    expect(tallies.map((t) => [t.stage, t.entries, t.reentries, t.wallMs / S])).toEqual([
      [Stage.Implement, 2, 1, 70],
      [Stage.CheckFix, 1, 0, 40],
    ]);
  });
  test("a window counts only the entries that began inside it, and a stage that came back as a re-entry", () => {
    const again = [...records, stage(100, Stage.Implement, Stage.CheckFix)];
    const tallies = stageTallies(spanStats(again, 110 * S, 70 * S));
    expect(tallies.map((t) => [t.stage, t.entries, t.reentries])).toEqual([
      [Stage.CheckFix, 0, 0],
      [Stage.Implement, 1, 1],
    ]);
  });
  test("external wait takes off the turn time inside the span, whichever span the turn started in", () => {
    const [first, second] = spanStats([stage(0, Stage.Implement), ...turn(5, 25), stage(10, Stage.CheckFix, Stage.Implement)], 30 * S);
    expect([first!.stats.externalWaitMs, second!.stats.externalWaitMs]).toEqual([5 * S, 5 * S]);
  });
  test("an event at a stage mark counts in the new stage; a check counts where its run started", () => {
    const edge: HistoryRecord[] = [stage(0, Stage.Implement), check(65, 10), stage(60, Stage.CheckFix, Stage.Implement), ...turn(60, 70)];
    const [impl, fix] = spanStats(edge, 100 * S);
    expect([impl!.stats.checks, impl!.stats.turns]).toEqual([1, 0]);
    expect([fix!.stats.checks, fix!.stats.turns]).toEqual([0, 1]);
  });
  test("merged tallies follow lifecycle order", () => {
    const a = stageTallies(spanStats(records, 100 * S));
    const b = stageTallies(spanStats([stage(0, Stage.Plan)], 10 * S));
    expect(mergeTallies([a, b], STAGE_ORDER).map((t) => t.stage)).toEqual([Stage.Plan, Stage.Implement, Stage.CheckFix]);
  });
  test("labels read as words, and an unknown stage as recorded", () => {
    expect(stageLabel(Stage.CiFix)).toBe("CI fixes");
    expect(stageLabel("later-stage")).toBe("later-stage");
  });
  test("the report, dashboard and sessions view show each stage", () => {
    const stages = workspaceStages(records, 100 * S, 0);
    expect(reportLines(stages)[0]).toContain("implement");
    expect(dashboardLines({ ...emptySummary(), turns: 1 }, 1, [], { stages }).join("\n")).toContain("Time per stage");
    expect(stagesSummaryLine(stages)).toBe("stages  implement 1m00s · check fixes 40s");
  });
  test("a window that holds only waiting still shows its stage time", () => {
    const stages = workspaceStages([stage(0, Stage.HumanReview)], 3600 * S, 0);
    expect(dashboardLines(emptySummary(), 1, [], { stages }).join("\n")).toContain("Time per stage");
  });
});

describe("export stage lines", () => {
  test("one line per span with its group, times and costs; only the last is open", () => {
    const lines = stageExportLines("w", [stage(0, Stage.Implement), ...turn(5, 25), stage(60, Stage.Ci, Stage.Implement)], 100 * S);
    expect(lines.map((l) => [l.stage.stage, l.stage.group, l.stage.open, l.stage.wall_ms])).toEqual([
      [Stage.Implement, "local", false, 60 * S],
      [Stage.Ci, "remote", true, 40 * S],
    ]);
    expect(stageExportLines("w", [stage(0, Stage.Ci), stage(10, Stage.Merged, Stage.Ci)], 100 * S).at(-1)!.stage).toMatchObject({ stage: Stage.Merged, open: false, wall_ms: 0 });
    expect(stageExportLines("w", [stage(0, Stage.Ci), stage(10, Stage.Merged, Stage.Ci)], 10 * S).at(-1)!.stage.open).toBe(false);
    expect(lines[0]!.stage).toMatchObject({ workspace: "w", entry: 1, turns: 1, output_tokens: 10, start: new Date(0).toISOString() });
    expect(lines[1]!.stage.from).toBe(Stage.Implement);
  });
});

describe("stage tracker", () => {
  let meta: string;
  let appended: HistoryRecord[];
  const store: HistoryStore = { append: (_ws, r) => appended.push(r), read: () => [], workspaces: () => [] };
  const bar = (current: Stage, mergeable = false) => ({ current, mergeable, cells: { [current]: Cell.Running } });

  beforeEach(() => {
    meta = mkdtempSync(join(tmpdir(), "overbridge-stage-"));
    appended = [];
  });

  afterEach(() => rmSync(meta, { recursive: true, force: true }));

  test("records a move once, with where it came from; an unchanged bar records nothing", () => {
    const t = createStageTracker(() => store, () => meta);
    t.note("w", bar(Stage.Plan), 1);
    t.note("w", bar(Stage.Plan), 2);
    t.note("w", bar(Stage.Implement), 3);
    expect(appended).toEqual([
      { kind: "stage", at: 1, stage: Stage.Plan, cell: Cell.Running },
      { kind: "stage", at: 3, stage: Stage.Implement, cell: Cell.Running, from: Stage.Plan },
    ]);
    expect(JSON.parse(readFileSync(stageFile("w", meta), "utf8"))).toEqual({ stage: Stage.Implement, at: 3 });
  });
  test.each([
    [{ stage: Stage.Ci, at: 999 }, undefined],
    [{ stage: Stage.Ci, at: 1000 }, Stage.Ci],
    [{ stage: Stage.Ci, at: 1001 }, Stage.Ci],
    [{ stage: Stage.Ci }, undefined],
    [{ stage: "future-stage", at: 1000 }, undefined],
  ])("recordedStage since 1000 reads %o as %s", (mark, stage) => {
    mkdirSync(join(meta, "progress"), { recursive: true });
    writeFileSync(stageFile("w", meta), JSON.stringify(mark));
    expect(recordedStage("w", 1000, meta)).toBe(stage);
  });

  test("recordedStage reads no file as no stage", () => {
    expect(recordedStage("w", 0, meta)).toBeUndefined();
  });

  test("a second sidebar seeing the same move records nothing", () => {
    createStageTracker(() => store, () => meta).note("w", bar(Stage.Ci), 1);
    createStageTracker(() => store, () => meta).note("w", bar(Stage.Ci), 2);
    expect(appended).toHaveLength(1);
    expect(existsSync(`${stageFile("w", meta)}.lock`)).toBe(false);
  });
  test("a held lock records nothing and costs no wait, and the next poll records the move", () => {
    const t = createStageTracker(() => store, () => meta);
    const lock = `${stageFile("w", meta)}.lock`;
    mkdirSync(lock, { recursive: true });
    const started = Date.now();
    t.note("w", bar(Stage.Ci), 1);
    expect(Date.now() - started).toBeLessThan(500);
    expect(appended).toHaveLength(0);
    rmdirSync(lock);
    t.note("w", bar(Stage.Ci), 2);
    expect(appended).toEqual([{ kind: "stage", at: 2, stage: Stage.Ci, cell: Cell.Running }]);
  });
  test("a move another sidebar recorded makes this one look again", () => {
    const a = createStageTracker(() => store, () => meta);
    a.note("w", bar(Stage.Plan), 1);
    createStageTracker(() => store, () => meta).note("w", bar(Stage.Implement), 2);
    utimesSync(stageFile("w", meta), new Date(), new Date(Date.now() + 5000));
    a.note("w", bar(Stage.Plan), 3);
    expect(appended.map((r) => (r.kind === "stage" ? r.stage : r.kind))).toEqual([Stage.Plan, Stage.Implement, Stage.Plan]);
  });
  test("a stage record survives the history file", () => {
    const files = fileStore(meta);
    const record: StageRecord = { kind: "stage", at: 5, stage: Stage.CiFix, cell: Cell.Failed, from: Stage.Ci };
    files.append("w", record);
    expect(files.read("w")).toEqual([record]);
  });
  test("a mergeable bar counts as the mergeable stage", () => {
    expect(trackedStage({ current: Stage.Merged, mergeable: true })).toBe(Stage.Mergeable);
  });
});
