import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { recordHistory } from "../src/agent-hook";
import { checkPressure, runSpans, runWait } from "../src/check-pressure";
import { type CheckRecord, type ClaudeEvent, type ClaudeRecord, claudeRecord, fileStore, foldHistory, type HistoryRecord, mergeSummaries, type SubagentRecord, type UsageRecord } from "../src/history";
import { extraLines, pressureLines, topSkillTokens } from "../src/history-report";
import { WaitCause } from "../src/wait-cause";
import { historyReport } from "../src/history-cli";
import { idleWorkspaces, lastTurnAt } from "../src/idle-workspaces";
import { idleFromState } from "../src/perf-deps";
import { greenAt, readGreens, recordGreens } from "../src/pr-green";
import { checkReruns, cycleRow, prRows } from "../src/pr-stats";
import { formatUsd, priceFor, type PriceTable, tokensCost, usageCost } from "../src/prices";
import { buildExport, type KeyValue } from "../src/stats-export";
import { lifecycleOf, type WorkspaceLinks } from "../src/stats-links";
import { emptyTokens, parseUsage, type TurnUsage } from "../src/usage";
import type { PrView } from "../src/top";

const S = 1000;
const ev = (at: number, event: ClaudeEvent, extra: Partial<ClaudeRecord> = {}): ClaudeRecord => ({ kind: "claude", at, event, ...extra });
const prices: PriceTable = { "model-a": { input: 3, output: 15, cacheWrite5m: 3.75, cacheWrite1h: 6, cacheRead: 0.3 }, "model-b": { input: 1, output: 5 } };
const use = (at: number, extra: Partial<UsageRecord> = {}): UsageRecord => ({ kind: "usage", at, ...emptyTokens(), input: 1_000_000, output: 100_000, calls: 2, models: { "model-a": 2 }, lastContext: 1000, peakContext: 1000, sidechainCalls: 0, ...extra });
const turn = (from: number, to: number, usage?: Partial<UsageRecord>, extra: HistoryRecord[] = []): HistoryRecord[] => [ev(from, "UserPromptSubmit", { session: "s1" }), ...extra, ev(to, "Stop", { session: "s1" }), ...(usage ? [use(to, usage)] : [])];

type Lines = { resourceSpans?: { resource: { attributes: KeyValue[] }; scopeSpans: { spans: { name: string; attributes: KeyValue[] }[] }[] }[]; reportFormat?: string; results: { tests: { extra: Record<string, number> }[] } }[];

function parsed(lines: object[]): Lines {
  const out: Lines = JSON.parse(JSON.stringify(lines));

  return out;
}

function pick<T>(v: T | undefined): T {
  if (v === undefined) throw new Error("missing");

  return v;
}

describe("prices (cost in USD)", () => {
  test("a price is matched by exact name, else the longest prefix", () => {
    expect(priceFor(prices, "model-a")).toBe(prices["model-a"]);
    expect(priceFor(prices, "model-a-20260101")).toBe(prices["model-a"]);
    expect(priceFor({ ...prices, "model-a-2": { input: 9, output: 9 } }, "model-a-20260101")?.input).toBe(9);
    expect(priceFor(prices, "other")).toBeUndefined();
  });

  test("tokens are priced per million, cache writes by lifetime", () => {
    const t = { ...emptyTokens(), input: 1_000_000, output: 100_000, cacheCreate: 2_000_000, cacheCreate1h: 1_000_000, cacheRead: 10_000_000 };

    // 3 + 1.5 + 3.75 + 6 + 3
    expect(tokensCost(t, prices["model-a"]!)).toBeCloseTo(17.25, 6);
  });

  test("a kind of token with no price makes the cost unknown, not zero", () => {
    expect(tokensCost({ ...emptyTokens(), input: 10, cacheRead: 5 }, prices["model-b"]!)).toBeUndefined();
    expect(tokensCost({ ...emptyTokens(), input: 1_000_000 }, prices["model-b"]!)).toBe(1);
  });

  test("a model with no price gives no cost; two models are priced separately", () => {
    const base = { ...emptyTokens(), input: 1_000_000 };
    expect(usageCost({ ...base, models: { unknown: 1 } }, prices)).toBeUndefined();
    expect(usageCost({ ...base, models: { "model-a": 1 } }, undefined)).toBeUndefined();
    // without per-model totals only a single-model turn can be priced
    expect(usageCost({ ...base, models: { "model-a": 1, "model-b": 1 } }, prices)).toBeUndefined();
    expect(usageCost({ ...base, models: { "model-a": 1 } }, prices)).toBe(3);
    const byModel = { "model-a": { ...emptyTokens(), input: 1_000_000 }, "model-b": { ...emptyTokens(), input: 1_000_000 } };
    expect(usageCost({ ...base, input: 2_000_000, models: { "model-a": 1, "model-b": 1 }, byModel }, prices)).toBe(4);
    expect(usageCost({ ...base, models: { x: 1 }, byModel: { x: base } }, prices)).toBeUndefined();
  });

  test("formats dollars", () => {
    expect(formatUsd(undefined)).toBe("n/a");
    expect(formatUsd(0.001)).toBe("<$0.01");
    expect(formatUsd(1.234)).toBe("$1.23");
  });

  test("the fold costs each turn and totals them, counting turns it could not price", () => {
    const f = foldHistory([...turn(0, 10 * S, {}), ...turn(20 * S, 30 * S, { models: { unknown: 1 } })], undefined, prices);

    expect(f.turns[0]!.costUsd).toBeCloseTo(4.5, 6);
    expect(f.turns[1]!.costUsd).toBeUndefined();
    expect(f.summary.cost).toEqual({ usd: f.summary.cost.usd, priced: 1, unpriced: 1 });
    expect(foldHistory(turn(0, 10 * S, {})).summary.cost).toEqual({ usd: 0, priced: 0, unpriced: 1 });
  });

  test("merged summaries add the costs", () => {
    const one = foldHistory(turn(0, 10 * S, {}), undefined, prices).summary;

    expect(mergeSummaries([one, one]).cost.priced).toBe(2);
    expect(mergeSummaries([one, one]).cost.usd).toBeCloseTo(9, 6);
  });
});

describe("usage transcripts: per-model totals and compactions", () => {
  const call = (id: string, model: string, usage: Record<string, number>, extra: Record<string, boolean> = {}) => JSON.stringify({ type: "assistant", message: { id, model, usage }, ...extra });

  test("keeps the totals per model", () => {
    const u = parseUsage([call("1", "m1", { input_tokens: 10, output_tokens: 1 }), call("2", "m2", { input_tokens: 5, output_tokens: 2 })].join("\n"))!;

    expect(u.byModel?.m1?.input).toBe(10);
    expect(u.byModel?.m2?.output).toBe(2);
  });

  test("a compaction boundary gives the trigger, the context before and the first call's context after", () => {
    const text = [
      call("1", "m1", { input_tokens: 1, cache_read_input_tokens: 9 }),
      JSON.stringify({ type: "system", subtype: "compact_boundary", compactMetadata: { trigger: "auto", preTokens: 150000 } }),
      call("2", "m1", { input_tokens: 100, cache_creation_input_tokens: 4000, cache_read_input_tokens: 0 }, { isSidechain: true }),
      call("3", "m1", { input_tokens: 200, cache_creation_input_tokens: 5000 }),
    ].join("\n");

    expect(parseUsage(text)?.compactions).toEqual([{ trigger: "auto", before: 150000, after: 5200 }]);
  });

  test("the fold counts compactions, their triggers, sizes and the turns between", () => {
    const comp = (trigger: string, before: number, after: number): Partial<UsageRecord> => ({ compactions: [{ trigger, before, after }] });

    const rec = [
      ev(0, "SessionStart", { source: "startup" }),
      ...turn(1 * S, 2 * S),
      ev(3 * S, "PreCompact", { trigger: "auto" }),
      ev(3 * S, "SessionStart", { source: "compact" }),
      ...turn(4 * S, 5 * S, comp("auto", 100, 20)),
      ...turn(6 * S, 7 * S),
      ...turn(8 * S, 9 * S),
      ev(10 * S, "PreCompact", { trigger: "manual" }),
      ...turn(11 * S, 12 * S, comp("manual", 80, 10)),
    ];

    const f = foldHistory(rec);

    expect(f.summary.compaction).toEqual({ count: 2, auto: 1, manual: 1, beforeSum: 180, afterSum: 30, measured: 2, gapTurns: 3, gaps: 1 });
    expect(f.compactions.map((c) => [c.trigger, c.before, c.after, c.turnsSincePrevious])).toEqual([["auto", 100, 20, undefined], ["manual", 80, 10, 3]]);
    expect(extraLines(f.summary).join("\n")).toContain("compact  2×");
  });

  test("a transcript chunk with a compaction and no calls is not a turn or a cost", () => {
    const f = foldHistory([...turn(0, 10 * S, {}), use(11 * S, { calls: 0, input: 0, output: 0, models: {}, compactions: [{ trigger: "auto", before: 5, after: 2 }] })], undefined, prices);

    expect(f.summary.tokens.turns).toBe(1);
    expect(f.summary.cost).toMatchObject({ priced: 1, unpriced: 0 });
  });

  test("the hook records the compaction event, trigger and session source", () => {
    expect(claudeRecord({ hook_event_name: "PreCompact", trigger: "auto" }, 1)).toEqual({ kind: "claude", at: 1, event: "PreCompact", trigger: "auto" });
    expect(claudeRecord({ hook_event_name: "SessionStart", source: "compact" }, 1)?.source).toBe("compact");
  });
});

describe("subagents", () => {
  const usage: TurnUsage = { ...emptyTokens(), input: 1_000_000, output: 0, calls: 1, models: { "model-a": 1 }, lastContext: 0, peakContext: 0, sidechainCalls: 1 };
  const sub: SubagentRecord = { kind: "subagent", at: 9 * S, agent: "a1", atype: "Explore", usage };

  const rec: HistoryRecord[] = [ev(1 * S, "SubagentStart", { agent: "a1", atype: "Explore" }), ev(9 * S, "SubagentStop", { agent: "a1", atype: "Explore" }), sub, ev(2 * S, "SubagentStart", { agent: "a2" }), ev(5 * S, "SubagentStop", { agent: "a2" })];

  test("duration from the start/stop pair, tokens and cost from the subagent record", () => {
    const f = foldHistory(rec, undefined, prices);

    expect(f.summary.subagents.count).toBe(2);
    expect(f.summary.subagents.ms).toBe(11 * S);
    expect(f.summary.subagents.measured).toBe(1);
    expect(f.summary.subagents.cost.usd).toBe(3);
    expect(f.summary.subagents.types.Explore).toMatchObject({ count: 1, ms: 8 * S, tokens: 1_000_000, usd: 3, priced: 1 });
    expect(f.summary.subagents.types.unknown?.count).toBe(1);
    expect(f.subagents.find((s) => s.agent === "a1")).toMatchObject({ start: 1 * S, end: 9 * S, durationMs: 8 * S, costUsd: 3 });
  });

  test("a usage record that sorts before its stop is merged, not duplicated", () => {
    const f = foldHistory([sub, ev(9 * S, "SubagentStop", { agent: "a1", atype: "Explore" })], undefined, prices);

    expect(f.subagents).toHaveLength(1);
    expect(f.summary.subagents).toMatchObject({ count: 1, measured: 1 });
  });

  test("the hook reads a stopped subagent's own transcript", () => {
    const dir = mkdtempSync(join(tmpdir(), "overbridge-sub-"));

    try {
      const path = join(dir, "agent.jsonl");
      Bun.write(path, JSON.stringify({ type: "assistant", isSidechain: true, message: { id: "x", model: "model-a", usage: { input_tokens: 7, output_tokens: 3 } } }) + "\n");
      const store = fileStore(join(dir, "h"));
      recordHistory("w", { hook_event_name: "SubagentStop", agent_id: "a1", agent_type: "Explore", agent_transcript_path: path }, store, 5, dir);
      const got = store.read("w");

      expect(got[0]).toMatchObject({ kind: "claude", event: "SubagentStop", agent: "a1", atype: "Explore" });
      expect(got[1]).toMatchObject({ kind: "subagent", agent: "a1", atype: "Explore", usage: { input: 7, output: 3 } });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("skill token cost", () => {
  const skillTurn = (from: number, skills: string[], usage: Partial<UsageRecord>) => [
    ev(from, "UserPromptSubmit", { session: "s1" }),
    ...skills.flatMap((s, i) => [ev(from + 1 + i, "PreToolUse", { id: `${from}${i}`, tool: "Skill", label: s }), ev(from + 2 + i, "PostToolUse", { id: `${from}${i}`, tool: "Skill", label: s })]),
    ev(from + 100, "Stop", { session: "s1" }),
    use(from + 100, usage),
  ];

  test("a turn's tokens and cost go to the skills it invoked, split equally", () => {
    const rec = [...skillTurn(0, ["a", "b"], { input: 1_000_000, output: 0 }), ...skillTurn(1000, ["a"], { input: 2_000_000, output: 0 }), ...turn(5000, 5100, {})];
    const s = foldHistory(rec, undefined, prices).summary;

    expect(s.skillTokens.a).toMatchObject({ turns: 2, tokens: 2_500_000, usd: 1.5 + 6 });
    expect(s.skillTokens.b).toMatchObject({ turns: 1, tokens: 500_000, usd: 1.5 });
    expect(topSkillTokens(s)[0]![0]).toBe("a");
  });

  test("without prices the tokens count and the cost is unknown", () => {
    const s = foldHistory(skillTurn(0, ["a"], {})).summary;

    expect(s.skillTokens.a).toMatchObject({ turns: 1, priced: 0, usd: 0 });
  });
});

describe("check queue pressure", () => {
  // a runs 0-20 with no wait; b queues 5-10 behind it and runs 10-30; c queues 12-20 and runs 20-25
  const run = (ws: string, start: number, runStart: number, end: number) => ({ ws, repo: "r", start: start * S, runStart: runStart * S, end: end * S });
  const spans = [run("w1", 0, 0, 20), run("w2", 5, 10, 30), run("w3", 12, 20, 25)];

  test("depth when joining, and the wait split into cap and gate", () => {
    const p = checkPressure(spans, { maxParallel: 2, hourOf: () => 9 });

    // b joined with a running (depth 1); c with a and b around (depth 2)
    expect(p).toMatchObject({ runs: 3, waited: 2, queuedMs: 13 * S, maxDepth: 2, maxParallel: 2 });
    // b waited 5-10 with only a running (1 < 2): all gate. c waited 12-20 with a and b running until 20: all cap.
    expect(p.capMs).toBe(8 * S);
    expect(p.gateMs).toBe(5 * S);
    expect(p.hours).toHaveLength(1);
    expect(p.hours[0]).toMatchObject({ hour: 9, runs: 3, waited: 2, depthSum: 3 });
  });

  test("with no cap known there is no split", () => {
    const p = checkPressure(spans, { hourOf: () => 0 });

    expect(p.capMs).toBe(0);
    expect(p.maxParallel).toBeUndefined();
  });

  test("recorded causes sum into totals and hours without a cap; a run recorded before causes is untracked", () => {
    const withCauses = [run("w1", 0, 0, 20), { ...run("w2", 5, 10, 30), waitsMs: { [WaitCause.Heavy]: 3 * S, [WaitCause.HeadOfLine]: 2 * S } }, run("w3", 12, 20, 25)];
    const p = checkPressure(withCauses, { hourOf: () => 9 });

    expect(p.waitsMs).toEqual({ heavy: 3 * S, headOfLine: 2 * S });
    expect(p.unattributedMs).toBe(0);
    expect(p.untrackedMs).toBe(8 * S);
    expect(p.hours[0]).toMatchObject({ waitsMs: { heavy: 3 * S, headOfLine: 2 * S }, unattributedMs: 0, untrackedMs: 8 * S });
    expect(pressureLines(p)).toContain("wait by cause: heavy slot (heavy-max-parallel) 3.0s, behind a waiting heavy check 2.0s, recorded before causes 8.0s");
    expect(pressureLines(p).at(-1)).toEndWith(" heavy-held 5.0s");
  });

  test("the part of a recorded run's wait its causes miss is unattributed", () => {
    const p = checkPressure([{ ...run("w1", 0, 10, 20), waitsMs: { [WaitCause.Load]: 4 * S } }], { hourOf: () => 9 });

    expect(p).toMatchObject({ unattributedMs: 6 * S, untrackedMs: 0 });
    expect(pressureLines(p)).toContain("wait by cause: load 4.0s, unattributed 6.0s");
  });

  test("a record's wait split reaches its span", () => {
    const rec: CheckRecord = { kind: "check", at: 30 * S, repo: "r", command: "x", cls: "other", queuedMs: 5 * S, runMs: 20 * S, exit: 0, heavy: true, waitsMs: { [WaitCause.Heavy]: 5 * S } };

    expect(runSpans("w", [rec])[0]?.waitsMs).toEqual({ heavy: 5 * S });
  });

  test("lines from a cached pressure with no split still render", () => {
    const cached = JSON.stringify(checkPressure(spans, { hourOf: () => 9 }), (k, v) => (k === "waitsMs" || k === "unattributedMs" ? undefined : v));

    expect(pressureLines(JSON.parse(cached))[0]).toStartWith("queue: 3 runs");
  });

  test("runs are bucketed by the hour they joined the queue", () => {
    const p = checkPressure(spans, { hourOf: (ms) => (ms < 6 * S ? 1 : 2) });

    expect(p.hours.map((h) => [h.hour, h.runs])).toEqual([[1, 2], [2, 1]]);
  });

  test("spans come from check records, and a run's wait facts can be looked up", () => {
    const rec: CheckRecord = { kind: "check", at: 30 * S, repo: "r", command: "x", cls: "other", queuedMs: 5 * S, runMs: 20 * S, exit: 0 };
    const all = [...spans.slice(0, 1), ...runSpans("w2", [rec])];

    expect(all[1]).toMatchObject({ start: 5 * S, runStart: 10 * S, end: 30 * S });
    expect(runWait(all, rec, "w2", 2)).toMatchObject({ depth: 1, waitedMs: 5 * S, capMs: 0, gateMs: 5 * S });
    expect(runWait(all, { ...rec, queuedMs: 0 }, "w2")).toBeUndefined();
  });
});

describe("idle workspaces", () => {
  const DAY = 86_400_000;
  const now = 100 * DAY;

  test("the last turn is the newest prompt or stop", () => {
    expect(lastTurnAt([ev(5, "UserPromptSubmit"), ev(9, "Stop"), ev(20, "PreToolUse")])).toBe(9);
    expect(lastTurnAt([])).toBeUndefined();
  });

  test("from state: only claimed, unpaused workspaces, with the whole history read for the last turn", () => {
    const store = { read: (ws: string) => (ws === "busy" ? [ev(now - DAY, "Stop")] : [ev(now - 20 * DAY, "Stop")]), append: () => undefined, workspaces: () => [] };
    const claim = { branch: "b", created: "" };

    const state = {
      version: 1 as const,
      workspaces: {
        busy: { created: "", repos: { app: claim } },
        stale: { created: "", repos: { app: claim } },
        bare: { created: "", repos: {} },
        frozen: { created: "", repos: { app: claim }, iceboxed: { since: "2026-01-01T00:00:00Z" } },
      },
    };

    expect(idleFromState(store, now, 7, state).map((w) => w.ws)).toEqual(["stale"]);
  });

  test("lists claims idle for N days, idlest first, from creation when there was never a turn", () => {
    const list = idleWorkspaces(
      [
        { ws: "fresh", lastTurnAt: now - 2 * DAY },
        { ws: "old", lastTurnAt: now - 10 * DAY },
        { ws: "older", lastTurnAt: now - 30 * DAY },
        { ws: "never", created: new Date(now - 8 * DAY).toISOString() },
        { ws: "frozen", lastTurnAt: now - 40 * DAY, paused: true },
        { ws: "unknown" },
      ],
      now,
      7,
    );

    expect(list.map((w) => [w.ws, w.idleDays])).toEqual([["older", 30], ["old", 10], ["never", 8]]);
    expect(list[2]!.lastTurnAt).toBeUndefined();
    expect(idleWorkspaces([{ ws: "a", lastTurnAt: now - 3 * DAY }], now, 3)).toHaveLength(1);
  });
});

describe("first green CI, from the PR batch", () => {
  const view = (rollup: NonNullable<PrView["statusCheckRollup"]>): PrView => ({ statusCheckRollup: rollup });
  const pass = (name: string, at: string) => ({ name, status: "COMPLETED", conclusion: "SUCCESS", completedAt: at });

  test("green once every check passed, at the newest completion", () => {
    expect(greenAt(view([pass("a", "2026-01-01T00:00:00Z"), pass("b", "2026-01-01T00:05:00Z")]), 0)).toBe("2026-01-01T00:05:00.000Z");
    expect(greenAt(view([pass("a", "2026-01-01T00:00:00Z"), { name: "b", status: "IN_PROGRESS" }]), 0)).toBeUndefined();
    expect(greenAt(view([pass("a", "2026-01-01T00:00:00Z"), { name: "b", status: "COMPLETED", conclusion: "FAILURE" }]), 0)).toBeUndefined();
    expect(greenAt(view([]), 0)).toBeUndefined();
    expect(greenAt(null, 0)).toBeUndefined();
    expect(greenAt(view([{ name: "a", status: "COMPLETED", conclusion: "SUCCESS" }]), Date.parse("2026-02-02T00:00:00Z"))).toBe("2026-02-02T00:00:00.000Z");
  });

  test("only the first green is kept, and only a change is written", () => {
    const dir = mkdtempSync(join(tmpdir(), "overbridge-green-"));

    try {
      const file = join(dir, "pr-green.json");
      expect(recordGreens("o/r", { 1: view([pass("a", "2026-01-01T00:00:00Z")]), 2: view([{ name: "a", status: "QUEUED" }]) }, 0, file)).toBe(1);
      expect(recordGreens("o/r", { 1: view([pass("a", "2026-03-01T00:00:00Z")]) }, 0, file)).toBe(0);
      expect(readGreens(file)).toEqual({ "o/r#1": "2026-01-01T00:00:00.000Z" });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("PR lifecycle from gh", () => {
  const raw = {
    createdAt: "2026-01-01T10:00:00Z",
    isDraft: false,
    author: { login: "me" },
    reviews: [
      { author: { login: "me" }, state: "COMMENTED", submittedAt: "2026-01-01T10:30:00Z" },
      { author: { login: "bot" }, state: "COMMENTED", submittedAt: "2026-01-01T12:00:00Z" },
      { author: { login: "boss" }, state: "APPROVED", submittedAt: "2026-01-01T15:00:00Z" },
      { author: { login: "x" }, state: "PENDING", submittedAt: "2026-01-01T09:00:00Z" },
    ],
    commits: [{ committedDate: "2026-01-01T09:00:00Z" }, { committedDate: "2026-01-01T11:00:00Z" }, { committedDate: "2026-01-02T00:00:00Z" }],
    statusCheckRollup: [{ conclusion: "SUCCESS", completedAt: "2026-01-01T10:20:00Z" }, { conclusion: "SKIPPED", completedAt: "2026-01-01T10:10:00Z" }],
  };

  test("first review ignores the author's own and pending ones; approval; commits after open; green", () => {
    expect(lifecycleOf(raw, [])).toEqual({
      readyAt: "2026-01-01T10:00:00Z",
      firstReviewAt: "2026-01-01T12:00:00Z",
      approvedAt: "2026-01-01T15:00:00Z",
      firstCommitAt: "2026-01-01T09:00:00Z",
      firstGreenAt: "2026-01-01T10:20:00Z",
      commits: 3,
      commitsAfterOpen: 2,
    });
  });

  test("ready is the first ready-for-review event, else the opening time unless it is a draft, and unknown when the events could not be read", () => {
    expect(lifecycleOf(raw, ["2026-01-01T11:00:00Z"]).readyAt).toBe("2026-01-01T11:00:00Z");
    expect(lifecycleOf({ ...raw, isDraft: true }, []).readyAt).toBeUndefined();
    expect(lifecycleOf(raw, undefined).readyAt).toBeUndefined();
  });

  test("a failing or pending check is not green", () => {
    expect(lifecycleOf({ ...raw, statusCheckRollup: [{ conclusion: "FAILURE" }] }, []).firstGreenAt).toBeUndefined();
    expect(lifecycleOf({ ...raw, statusCheckRollup: [{ status: "IN_PROGRESS" }] }, []).firstGreenAt).toBeUndefined();
  });
});

describe("PR rows: cost, reruns, rework, time to green, review wait; cycle time", () => {
  const links: WorkspaceLinks = {
    v: 1,
    ws: "w",
    observedAt: 0,
    created: "2026-01-01T00:00:00Z",
    agent: "claude",
    repos: [
      {
        repo: "app",
        slug: "o/app",
        claimedPr: 2,
        prs: [
          { number: 1, state: "merged", createdAt: "2026-01-01T02:00:00Z", firstCommitAt: "2026-01-01T01:00:00Z", firstGreenAt: "2026-01-01T02:30:00Z", mergedAt: "2026-01-01T04:00:00Z", readyAt: "2026-01-01T02:00:00Z", firstReviewAt: "2026-01-01T03:00:00Z", approvedAt: "2026-01-01T03:30:00Z", commitsAfterOpen: 2 },
          { number: 2, state: "merged", createdAt: "2026-01-01T06:00:00Z", firstCommitAt: "2026-01-01T05:00:00Z", mergedAt: "2026-01-01T09:00:00Z" },
        ],
      },
    ],
    items: [{ id: "ENG-1", provider: "jira" }],
  };

  const at = (iso: string) => Date.parse(iso);
  const check = (when: string, exit: number): CheckRecord => ({ kind: "check", at: at(when), repo: "app", command: "just check", group: "check", cls: "other", queuedMs: 0, runMs: 1000, exit });

  const rec: HistoryRecord[] = [
    ...turn(at("2026-01-01T01:00:00Z"), at("2026-01-01T01:10:00Z"), {}),
    ...turn(at("2026-01-01T03:00:00Z"), at("2026-01-01T03:10:00Z"), {}),
    ...turn(at("2026-01-01T07:00:00Z"), at("2026-01-01T07:10:00Z"), { models: { unknown: 1 } }),
    check("2026-01-01T01:20:00Z", 1),
    check("2026-01-01T01:30:00Z", 1),
    check("2026-01-01T01:40:00Z", 0),
    check("2026-01-01T07:20:00Z", 0),
  ];

  test("check reruns are runs after a failed run of the same command; a pass resets, a killed run changes nothing", () => {
    expect(checkReruns(rec).map((r) => r.at)).toEqual([at("2026-01-01T01:30:00Z"), at("2026-01-01T01:40:00Z")]);
    // another command in the same group that passes is not a rerun
    expect(checkReruns([check("2026-01-01T01:00:00Z", 1), { ...check("2026-01-01T01:10:00Z", 0), command: "just lint" }])).toHaveLength(0);
    expect(checkReruns([check("2026-01-01T01:00:00Z", 1), { ...check("2026-01-01T01:10:00Z", 143), killed: true }, check("2026-01-01T01:20:00Z", 0)])).toHaveLength(1);
  });

  test("turns, cost and reruns belong to the PR open at the time", () => {
    const [one, two] = prRows("w", rec, links, prices);

    expect(one).toMatchObject({ repo: "o/app", number: 1, turns: 2, checkReruns: 2, unpricedTurns: 0, commitsAfterOpen: 2, item: "ENG-1" });
    expect(one!.costUsd).toBeCloseTo(9, 6);
    expect(two).toMatchObject({ number: 2, turns: 1, checkReruns: 0, unpricedTurns: 1 });
    expect(two!.costUsd).toBeUndefined();
  });

  test("time to green and review wait", () => {
    const [one, two] = prRows("w", [], links);

    expect(one).toMatchObject({ openToGreenMs: 30 * 60_000, greenToMergeMs: 90 * 60_000, openToMergeMs: 2 * 3600_000, reviewWaitMs: 3600_000, reviewResolveMs: 30 * 60_000 });
    expect(two!.openToGreenMs).toBeUndefined();
    expect(two!.openToMergeMs).toBe(3 * 3600_000);
  });

  test("cycle: created, first commit, PR opened, merged, once every PR merged", () => {
    expect(cycleRow(links)).toMatchObject({ items: ["ENG-1"], toFirstCommitMs: 3600_000, toPrMs: 3600_000, toMergeMs: 9 * 3600_000 - 2 * 3600_000, totalMs: 9 * 3600_000, mergedAt: "2026-01-01T09:00:00Z" });
    const open = { ...links, repos: [{ ...links.repos[0]!, prs: [links.repos[0]!.prs[0]!, { number: 2, state: "open" as const }] }] };

    expect(cycleRow(open)?.mergedAt).toBeUndefined();
    expect(cycleRow(open)?.totalMs).toBeUndefined();
    expect(cycleRow(undefined)).toBeUndefined();
  });
});

describe("export and history report carry the new stats", () => {
  const dir0 = () => mkdtempSync(join(tmpdir(), "overbridge-pstats-"));
  const attr = (list: KeyValue[], key: string) => list.find((a) => a.key === key)?.value;
  const links: WorkspaceLinks = { v: 1, ws: "w", observedAt: 0, created: "2026-01-01T00:00:00Z", agent: "claude", repos: [{ repo: "app", slug: "o/app", prs: [{ number: 1, state: "merged", createdAt: "2026-01-01T02:00:00Z", firstGreenAt: "2026-01-01T02:30:00Z", mergedAt: "2026-01-01T04:00:00Z" }] }], items: [] };

  const rec: HistoryRecord[] = [
    ...turn(Date.parse("2026-01-01T03:00:00Z"), Date.parse("2026-01-01T03:01:00Z"), {}, [ev(Date.parse("2026-01-01T03:00:10Z"), "PreToolUse", { id: "s", tool: "Skill", label: "sk" }), ev(Date.parse("2026-01-01T03:00:20Z"), "PostToolUse", { id: "s", tool: "Skill", label: "sk" })]),
    ev(Date.parse("2026-01-01T03:02:00Z"), "PreCompact", { trigger: "auto" }),
    ev(Date.parse("2026-01-01T03:03:00Z"), "SubagentStart", { agent: "a" }),
    ev(Date.parse("2026-01-01T03:04:00Z"), "SubagentStop", { agent: "a" }),
    { kind: "check", at: 40 * S, repo: "app", command: "x", cls: "other", queuedMs: 5 * S, runMs: 10 * S, exit: 0 },
  ];

  test("turn cost, skill tokens, compaction and subagent spans, PR lifecycle, cycle and idle attributes", () => {
    const lines = parsed(buildExport({ workspaces: [{ ws: "w", records: rec, links, idle: { days: 9, candidate: true } }], now: 1, prices, maxParallel: 1 }));
    const trace = pick(lines.find((l) => l.resourceSpans));
    const res: KeyValue[] = pick(pick(trace.resourceSpans)[0]).resource.attributes;
    const spans = pick(pick(trace.resourceSpans)[0]).scopeSpans[0]!.spans;
    const turnSpan = spans.find((s) => s.name === "invoke_agent")!;

    expect(attr(turnSpan.attributes, "overbridge.cost.usd")).toEqual({ doubleValue: 4.5 });
    expect(attr(spans.find((s) => s.name === "execute_tool")!.attributes, "overbridge.skill.tokens")).toEqual({ intValue: "1100000" });
    expect(attr(spans.find((s) => s.name === "overbridge.compaction")!.attributes, "overbridge.compaction.trigger")).toEqual({ stringValue: "auto" });
    expect(attr(spans.find((s) => s.name === "overbridge.subagent")!.attributes, "overbridge.subagent.duration_ms")).toEqual({ intValue: "60000" });
    expect(attr(res, "overbridge.cost.usd")).toEqual({ doubleValue: 4.5 });
    expect(attr(res, "overbridge.pr.open_to_green_ms")).toEqual({ arrayValue: { values: [{ intValue: "1800000" }] } });
    expect(attr(res, "overbridge.pr.review_wait_ms")).toEqual({ arrayValue: { values: [{ intValue: "-1" }] } });
    expect(attr(res, "overbridge.pr.cost_usd")).toEqual({ arrayValue: { values: [{ stringValue: "4.5" }] } });
    expect(attr(res, "overbridge.cycle.total_ms")).toEqual({ intValue: String(4 * 3600_000) });
    expect(attr(res, "overbridge.idle.days")).toEqual({ doubleValue: 9 });
    expect(attr(res, "overbridge.idle.candidate")).toEqual({ boolValue: true });
  });

  test("without prices there is no cost attribute at all", () => {
    const lines = parsed(buildExport({ workspaces: [{ ws: "w", records: rec, links }], now: 1 }));
    const trace = pick(lines.find((l) => l.resourceSpans));

    expect(JSON.stringify(trace)).not.toContain("overbridge.cost.usd");
  });

  test("a CTRF report carries the queue depth and the cap/gate split when the run waited", () => {
    const lines = parsed(buildExport({ workspaces: [{ ws: "w", records: rec }], now: 1, maxParallel: 1 }));
    const ctrf = pick(lines.find((l) => l.reportFormat));
    const extra = pick(ctrf.results.tests[0]).extra;

    expect(extra).toMatchObject({ queue_ms: 5000 });
    expect(extra.queue_depth).toBe(0);
    expect(extra.cap_wait_ms).toBe(0);
  });

  test("overbridge history --by prs|skills|queue and --idle", () => {
    const dir = dir0();

    try {
      const store = fileStore(dir);

      for (const r of rec) store.append("w", r);
      const deps = { prices, links: () => links, maxParallel: 1 };
      const base = { idle: false, json: false };

      expect(historyReport({ ...base, by: "prs" }, store, deps, 0)).toContain("o/app#1");
      expect(historyReport({ ...base, by: "prs" }, store, deps, 0)).toContain("open→green 30m00s");
      expect(historyReport({ ...base, by: "skills" }, store, deps, 0)).toContain("sk");
      expect(historyReport({ ...base, by: "queue" }, store, deps, 0)).toContain("queue: 1 runs");
      expect(JSON.parse(historyReport({ ...base, by: "skills", json: true }, store, deps, 0))[0]).toMatchObject({ name: "sk", turns: 1 });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
