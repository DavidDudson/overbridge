import { describe, expect, test } from "bun:test";
import type { ClaudeRecord, HistoryRecord, ReviewerTally, ReviewRecord, SubagentRecord } from "../src/history";
import { emptyTokens } from "../src/usage";
import { enrichReview, panelsOf, triggerFrom } from "../src/review-enrich";

const PRICES = { "claude-x": { input: 1, output: 1 } };

const start = (agent: string, at: number): ClaudeRecord => ({ kind: "claude", at, event: "SubagentStart", agent });
const stop = (agent: string, at: number): ClaudeRecord => ({ kind: "claude", at, event: "SubagentStop", agent });
const usage = (agent: string, at: number, tokens = 1_000_000): SubagentRecord => ({ kind: "subagent", at, agent, usage: { ...emptyTokens(), input: tokens, output: 0, calls: 1, models: { "claude-x": 1 }, byModel: { "claude-x": { ...emptyTokens(), input: tokens } }, lastContext: 0, peakContext: 0, sidechainCalls: 1 } });
const skill = (label: string, at: number): ClaudeRecord => ({ kind: "claude", at, event: "PreToolUse", tool: "Skill", label, id: label + at });
const tally = (name: string, o: Partial<ReviewerTally> = {}): ReviewerTally => ({ name, inScope: true, found: { changeRequested: 0, nit: 0, future: 0 }, kept: { changeRequested: 0, nit: 0, future: 0 }, status: "ok", ...o });
const review = (at: number, reviewers: ReviewerTally[], o: Partial<ReviewRecord> = {}): ReviewRecord => ({ kind: "review", at, own: true, reviewers, skipped: [], ...o });
const subs = (...rows: [string, number, number][]): HistoryRecord[] => rows.flatMap(([id, s, e]) => [start(id, s), stop(id, e), usage(id, e)]);

describe("triggerFrom", () => {
  test("ship-pr and review-pr win over the mob-review skill they call", () => {
    expect(triggerFrom([skill("overbridge:ship-pr", 100), skill("overbridge-review:mob-review", 200)], 300)).toBe("ship-pr");
    expect(triggerFrom([skill("review-pr", 100), skill("mob-review", 200)], 300)).toBe("review-pr");
    expect(triggerFrom([skill("mob-review", 200)], 300)).toBe("manual");
    expect(triggerFrom([skill("ship-pr", 100)], 100 + 4 * 3_600_000)).toBeUndefined();
    expect(triggerFrom([], 300)).toBeUndefined();
  });
});

describe("enrichReview", () => {
  test("matches each reviewer to the subagent that stopped at its result file, one to one, with queue wait and cost", () => {
    const rec = review(100_000, [tally("a", { endedAt: 50_000 }), tally("b", { endedAt: 51_000 })], { startedAt: 10_000 });
    const out = enrichReview(rec, [...subs(["s1", 30_000, 50_100], ["s2", 12_000, 51_050])], PRICES);
    expect(out.reviewers[0]).toMatchObject({ name: "a", queueMs: 20_000, tokens: 1_000_000, costUsd: 1 });
    expect(out.reviewers[1]).toMatchObject({ name: "b", queueMs: 2000 });
    expect(out.costUsd).toBe(2);
    expect(out.derived).toBe(true);
  });

  test("a subagent is matched to one reviewer only, and none beyond the match window", () => {
    const rec = review(100_000, [tally("a", { endedAt: 50_000 }), tally("b", { endedAt: 50_500 })], { startedAt: 10_000 });
    const out = enrichReview(rec, subs(["s1", 12_000, 50_200]), PRICES);
    expect(out.reviewers.filter((t) => t.costUsd !== undefined)).toHaveLength(1);
    const far = enrichReview(review(100_000, [tally("a", { endedAt: 50_000 })], { startedAt: 10_000 }), subs(["s1", 12_000, 90_000]), PRICES);
    expect(far.reviewers[0]?.costUsd).toBeUndefined();
  });

  test("never replaces what the record already has", () => {
    const rec = review(100_000, [tally("a", { endedAt: 50_000, costUsd: 9, queueMs: 1 })], { startedAt: 10_000, trigger: "manual" });
    const out = enrichReview(rec, [...subs(["s1", 12_000, 50_100]), skill("ship-pr", 20_000)], PRICES);
    expect(out.reviewers[0]).toMatchObject({ costUsd: 9, queueMs: 1 });
    expect(out.trigger).toBe("manual");
  });

  test("backfills an old record: trigger from the Skill call, start and wall time from the subagents' starts", () => {
    const rec = review(1_000_000, [tally("a"), tally("b")]);
    const out = enrichReview(rec, [skill("ship-pr", 900_000), ...subs(["s1", 920_000, 990_000], ["s2", 925_000, 995_000])], PRICES);
    expect(out).toMatchObject({ trigger: "ship-pr", startedAt: 920_000, wallMs: 80_000, derived: true });
    expect(out.costUsd).toBeUndefined();
    expect(out.reviewers[0]?.costUsd).toBeUndefined();
  });

  test("a record with nothing to add passes through unchanged, and one subagent is no panel", () => {
    const rec = review(1_000_000, [tally("a")]);
    expect(enrichReview(rec, [], PRICES)).toEqual(rec);
    expect(enrichReview(rec, subs(["s1", 990_000, 995_000]), PRICES).startedAt).toBeUndefined();
  });

  test("is the same every time", () => {
    const rec = review(1_000_000, [tally("a")]);
    const records = [skill("ship-pr", 900_000), ...subs(["s1", 920_000, 990_000], ["s2", 925_000, 995_000])];
    expect(enrichReview(enrichReview(rec, records, PRICES), records, PRICES)).toEqual(enrichReview(rec, records, PRICES));
  });
});

describe("panelsOf", () => {
  test("enriches each review record with its workspace", () => {
    const records: HistoryRecord[] = [skill("review-pr", 10), review(500, [tally("a")]), { kind: "claude", at: 1, event: "Stop" }];
    const panels = panelsOf("w", records);
    expect(panels).toHaveLength(1);
    expect(panels[0]).toMatchObject({ ws: "w", record: { trigger: "review-pr" } });
  });
});
