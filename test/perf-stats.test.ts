import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { type CheckRecord, type ClaudeEvent, type ClaudeRecord, claudeRecord, foldHistory, type HistoryRecord, mergeSummaries, type SubagentRecord, type UsageRecord } from "../src/history";
import { extraLines, topSkillTokens } from "../src/history-report";
import { lastTurnAt } from "../src/idle-workspaces";

import { greenAt, readGreens, recordGreens } from "../src/pr-green";
import { checkReruns } from "../src/pr-stats";
import { formatUsd, priceFor, type PriceTable, tokensCost, usageCost } from "../src/prices";
import { emptyTokens, parseUsage, type TurnUsage } from "../src/usage";
import type { PrView } from "../src/top";

const S = 1000;
const ev = (at: number, event: ClaudeEvent, extra: Partial<ClaudeRecord> = {}): ClaudeRecord => ({ kind: "claude", at, event, ...extra });
const prices: PriceTable = { "model-a": { input: 3, output: 15, cacheWrite5m: 3.75, cacheWrite1h: 6, cacheRead: 0.3 }, "model-b": { input: 1, output: 5 } };
const use = (at: number, extra: Partial<UsageRecord> = {}): UsageRecord => ({ kind: "usage", at, ...emptyTokens(), input: 1_000_000, output: 100_000, calls: 2, models: { "model-a": 2 }, lastContext: 1000, peakContext: 1000, sidechainCalls: 0, ...extra });
const turn = (from: number, to: number, usage?: Partial<UsageRecord>, extra: HistoryRecord[] = []): HistoryRecord[] => [ev(from, "UserPromptSubmit", { session: "s1" }), ...extra, ev(to, "Stop", { session: "s1" }), ...(usage ? [use(to, usage)] : [])];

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


describe("idle workspaces", () => {
  test("the last turn is the newest prompt or stop", () => {
    expect(lastTurnAt([ev(5, "UserPromptSubmit"), ev(9, "Stop"), ev(20, "PreToolUse")])).toBe(9);
    expect(lastTurnAt([])).toBeUndefined();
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

describe("PR rows: cost, reruns, rework, time to green, review wait; cycle time", () => {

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
});
