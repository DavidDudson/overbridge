import { describe, expect, test } from "bun:test";
import { promptTitle } from "../src/turn-snapshot";
import { categoryOf, categoryTotals, type Category, type CategoryFacts } from "../src/turn-category";
import { entriesOf, renderCategories } from "../src/turns";
import type { UsageRecord } from "../src/history";
import type { RingTurn } from "../src/turn-snapshot";

// eslint-disable-next-line no-control-regex -- stripping colour codes is the point
const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const facts = (over: Partial<CategoryFacts>): CategoryFacts => ({ prompt: "do it", tools: [], labels: [], checks: 0, files: 0, ...over });

describe("promptTitle", () => {
  test("a task notification is named by its summary, else status and id, with a count of the rest", () => {
    const one = '<task-notification>\n<task-id>b7x</task-id>\n<status>completed</status>\n<summary>Background command "overbridge check overbridge -- lint" completed (exit code 0)</summary>\n</task-notification>';
    const bare = "<task-notification>\n<task-id>b7x</task-id>\n<status>failed</status>\n</task-notification>";

    expect(promptTitle(one)).toBe('task: Background command "overbridge check overbridge -- lint" completed (exit code 0)');
    expect(promptTitle(bare)).toBe("task: failed #b7x");
    expect(promptTitle(`${bare}\n${bare}`)).toBe("task: failed #b7x (+1 more)");
    expect(promptTitle("fix the bug\nmore")).toBe("fix the bug");
  });
});

describe("categoryOf", () => {
  test.each<[string, Partial<CategoryFacts>, Category]>([
    ["slash command goal", { prompt: "/resolve-feedback 12" }, "feedback"],
    ["merge-main goal", { prompt: "/merge-main" }, "syncing main"],
    ["watch ci task", { prompt: "overbridge watch: CI failed on x" }, "fixing CI"],
    ["finished check task", { prompt: 'task: Background command "overbridge check a -- vitest run" completed' }, "validating"],
    ["review skill", { labels: ["mob-review"], tools: [["Skill", 1]] }, "reviewing"],
    ["push", { labels: ["git push"], tools: [["Bash", 1]] }, "shipping"],
    ["check run", { checks: 2, tools: [["Bash", 2], ["Edit", 1]] }, "validating"],
    ["edits", { tools: [["Edit", 3], ["Read", 5]] }, "implementing"],
    ["plan mode", { tools: [["ExitPlanMode", 1], ["Read", 4]] }, "planning"],
    ["subagents", { tools: [["Agent", 2], ["Read", 1]] }, "delegating"],
    ["polling", { tools: [["Poll", 3], ["Read", 1]] }, "waiting"],
    ["reading", { tools: [["Read", 4], ["Grep", 2]] }, "exploring"],
    ["no calls", {}, "other"],
    ["odd tools", { tools: [["Bash", 2]] }, "other"],
  ])("%s", (_name, over, want) => {
    expect(categoryOf(facts(over))).toBe(want);
  });
});

describe("categories panel", () => {
  const ring: RingTurn[] = [
    { at: 1_000, start: { a: "x" }, end: { a: "y" }, endedAt: 61_000, prompt: "/mob-review" },
    { at: 70_000, start: { a: "y" }, end: { a: "y" }, endedAt: 100_000, prompt: "plan it" },
    { at: 110_000, start: { a: "y" }, end: { a: "z" }, endedAt: 140_000, prompt: "/mob-review" },
  ];

  const usage = (at: number, input: number, output: number): UsageRecord => ({ kind: "usage", at, input, output, cacheCreate: 0, cacheCreate1h: 0, cacheRead: 100, thinking: 0, calls: 1, webSearch: 0, webFetch: 0, models: {}, lastContext: 0, peakContext: 0, sidechainCalls: 0 });

  test("tokens join the turn whose stop wrote them, never the next turn", () => {
    const entries = entriesOf(ring, [usage(61_500, 10, 5), usage(140_500, 20, 8)], 150_000);

    expect(entries.map((e) => [e.category, e.tokens, e.output])).toEqual([["reviewing", 128, 8], ["other", undefined, undefined], ["reviewing", 115, 5]]);
  });

  test("a usage record landing after the next prompt began still belongs to the turn it followed", () => {
    const tight: RingTurn[] = [
      { at: 1_000, start: { a: "x" }, end: { a: "y" }, endedAt: 10_000, prompt: "/mob-review" },
      { at: 13_000, start: { a: "y" }, prompt: "plan it" },
    ];

    const entries = entriesOf(tight, [usage(15_000, 10, 5)], 20_000);

    expect(entries.map((e) => [e.prompt, e.tokens])).toEqual([["plan it", undefined], ["/mob-review", 115]]);
  });

  test("totals sum time and tokens per category, longest first", () => {
    const { rows, total } = categoryTotals(entriesOf(ring, [usage(61_500, 10, 5), usage(140_500, 20, 8)], 150_000));

    expect(rows.map((r) => [r.category, r.turns, r.ms, r.tokens])).toEqual([["reviewing", 2, 90_000, 243], ["other", 1, 30_000, 0]]);
    expect(total).toMatchObject({ turns: 3, ms: 120_000, tokens: 243, output: 13 });
    expect(strip(renderCategories(entriesOf(ring, [], 150_000), 80, 8).join("\n"))).toContain("reviewing");
  });
});
