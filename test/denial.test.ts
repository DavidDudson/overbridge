import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { denialRows } from "../src/denial";
import { type DenialRecord, fileStore, type HistoryRecord, summarize } from "../src/history";
import { denialTableLines, summaries, summaryLines } from "../src/history-report";
import { dashboardLines, DENIAL_DEFAULT, renderDenials } from "../src/perf-views";

const S = 1000;
const strip = (s: string) => s.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "");
const stop: HistoryRecord = { kind: "claude", at: 1, event: "Stop" };
const denial = (at: number, over: Partial<DenialRecord> = {}): DenialRecord => ({ kind: "denial", at: at * S, source: "guard", tool: "Bash", rule: "guard:branch-changes-go-through-overbridge-checkout", reason: "branch changes go through `overbridge checkout`", ...over });

let dir: string;

const fill = (store: ReturnType<typeof fileStore>, records: readonly HistoryRecord[]) => {
  for (const r of records) store.append("w1", r);
};

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "overbridge-denial-"));
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));


describe("denialRows", () => {
  const ws = [
    { ws: "a", records: [denial(10), denial(20), denial(30, { source: "user", rule: "user:edit", tool: "Edit", reason: "r" }), stop] },
    { ws: "b", records: [denial(40, { reason: "newer wording" }), denial(5, { rule: "guard:other", reason: "o", cls: "other" })] },
  ];

  test("counts per source and rule across workspaces, most refused first", () => {
    const rows = denialRows(ws);
    expect(rows.map((r) => [r.rule, r.count, r.workspaces])).toEqual([
      ["guard:branch-changes-go-through-overbridge-checkout", 3, ["a", "b"]],
      ["user:edit", 1, ["a"]],
      ["guard:other", 1, ["b"]],
    ]);
    expect(rows[0]).toMatchObject({ source: "guard", reason: "newer wording", firstAt: 10 * S, lastAt: 40 * S, tools: ["Bash"], commandClasses: [] });
    expect(rows[2]!.commandClasses).toEqual(["other"]);
  });

  test("the same rule from another source is another case", () => {
    const rows = denialRows([{ ws: "a", records: [denial(1), denial(2, { source: "classifier" })] }]);
    expect(rows).toHaveLength(2);
  });

  test("a window drops older denials", () => {
    expect(denialRows(ws, 25 * S).map((r) => r.count)).toEqual([1, 1]);
    expect(denialRows(ws, 100 * S)).toEqual([]);
  });

  test("a denial record does not disturb the summary", () => {
    expect(summarize([denial(1)]).turns).toBe(0);
  });
});

describe("views", () => {
  const records: HistoryRecord[] = [denial(100), denial(200), denial(300, { source: "user", rule: "user:bash", tool: "Bash", reason: "the user rejected the tool call" })];

  test("history summaries carry the denial table lines", () => {
    const store = fileStore(dir);
    fill(store, records);
    const [row] = summaries(store, undefined, undefined, 500 * S);
    expect(row!.denials!.map((d) => d.count)).toEqual([2, 1]);
    const lines = summaryLines(row!).filter((l) => l.startsWith("  denied"));
    expect(lines).toHaveLength(2);
    expect(lines[0]).toContain("guard");
    expect(lines[0]).toContain("2×");
  });

  test("denialTableLines: source, rule, count, workspaces, last seen", () => {
    const [line] = denialTableLines(denialRows([{ ws: "w1", records }]), 400 * S);
    expect(line).toContain("guard      guard:branch-changes-go-through-overbridge-checkout");
    expect(line).toContain("2×");
    expect(line).toContain("1 ws");
    expect(line).toContain("last 3m");
  });

  test("renderDenials draws a row per case, the selected one's detail and a sort legend", () => {
    const rows = denialRows([{ ws: "w1", records }]);
    const screen = renderDenials(rows, { selected: 0, offset: 0 }, { height: 20, width: 140, windowLabel: "7d", sort: DENIAL_DEFAULT }, 400 * S).map(strip).join("\n");
    expect(screen).toContain("Tool denials · 7d · by count ▼");
    expect(screen).toContain("▼count");
    expect(screen).toContain("guard:branch-changes-go-through-overbridge-checkout");
    expect(screen).toContain("why     branch changes go through");
    expect(screen).toContain("in      w1");
    expect(screen).toContain("2 cases, 3 denials");
    expect(screen).toContain("s order");
  });

  test("renderDenials says what is empty, and the dashboard lists the top cases", () => {
    expect(renderDenials([], { selected: 0, offset: 0 }, { height: 20, width: 100, windowLabel: "24h" }).map(strip).join("\n")).toContain("no denials");
    const lines = dashboardLines(summarize([]), 1, [], { denials: denialRows([{ ws: "w1", records }]) }).map(strip);
    expect(lines.some((l) => l.includes("Tool denials"))).toBe(true);
  });
});
