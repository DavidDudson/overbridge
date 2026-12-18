import { describe, expect, test } from "bun:test";
import type { PrRow } from "../src/pr-rows";
import { foldStacks, ownRow, ownRows, prCount, stackPrefix, stacksIn, summaryOf, toggleStack } from "../src/pr-stacks";
import { prPanelBadge } from "../src/my-badges";
import { ICON } from "../src/icons";
import { badgeFromIcons } from "../src/tab-badge";
import { prsView } from "../src/prs-view";
import { reviewsView } from "../src/reviews-view";
import { moveAcross, splitHeight } from "../src/prlist-run";
import { Action } from "../src/keys";
import { stageOf, Stage } from "../src/pr-stage";

const stripAnsi = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const row = (n: number, over: Partial<PrRow> = {}): PrRow => ({
  repo: "o/r",
  number: n,
  title: `pr ${n}`,
  url: `https://github.com/o/r/pull/${n}`,
  author: "a",
  draft: false,
  updatedAt: "2026-12-01T00:00:00Z",
  ci: "success",
  decision: "APPROVED",
  mergeable: "MERGEABLE",
  mergeState: "CLEAN",
  ...over,
});

// main <- a (1) <- b (2) <- c (3); 9 stands alone
const bottom = row(1, { branch: "a", base: "main" });
const middle = row(2, { branch: "b", base: "a", mergeState: "BLOCKED" });
const top = row(3, { branch: "c", base: "b", mergeState: "BLOCKED" });
const alone = row(9, { branch: "z", base: "main" });

describe("stacksIn", () => {
  test("links base to head within a repo, bottom first", () => {
    const [s, ...more] = stacksIn([top, alone, middle, bottom]);

    expect(more).toEqual([]);
    expect(s?.key).toBe(bottom.url);
    expect(s?.layers.map((l) => [l.row.number, l.depth])).toEqual([[1, 0], [2, 1], [3, 2]]);
  });

  test("a branched stack keeps each layer under its parent, and only the last sibling closes", () => {
    const side = row(4, { branch: "d", base: "a" });
    const [s] = stacksIn([bottom, middle, top, side]);

    expect(s?.layers.map((l) => [l.row.number, l.depth])).toEqual([[1, 0], [2, 1], [3, 2], [4, 1]]);
    expect(foldStacks([bottom, middle, top, side], new Set()).map((r) => r.stack?.size)).toEqual([4]);
    expect(foldStacks([bottom, middle, top, side], new Set([bottom.url])).map(stackPrefix)).toEqual(["▾ 4 ", "├ ", "  └ ", "└ "]);
  });

  test("a head branch two PRs share, or a fork's head branch, holds no stack up", () => {
    const twin = row(5, { branch: "a", base: "release" });

    expect(stacksIn([bottom, twin, middle])).toEqual([]);
    expect(stacksIn([row(10, { branch: "main", base: "main", crossRepo: true }), row(11, { branch: "x", base: "main" })])).toEqual([]);
  });

  test("a branch of the same name in another repo, a merged PR or a lone PR is no stack", () => {
    expect(stacksIn([bottom, row(2, { repo: "o/other", branch: "b", base: "a" })])).toEqual([]);
    expect(stacksIn([row(1, { branch: "a", base: "main", merged: true }), middle])).toEqual([]);
    expect(stacksIn([alone])).toEqual([]);
  });
});

describe("summaryOf", () => {
  test("folds every layer's trouble into the bottom PR", () => {
    const s = summaryOf([bottom, row(2, { ci: "failure", failing: ["lint"], humanThreads: 1 }), row(3, { mergeable: "CONFLICTING", humanThreads: 2, updatedAt: "2026-12-05T00:00:00Z" })]);

    expect(s.url).toBe(bottom.url);
    expect(s.ci).toBe("failure");
    expect(s.mergeable).toBe("CONFLICTING");
    expect(s.humanThreads).toBe(3);
    expect(s.failing).toEqual(["lint"]);
    expect(s.updatedAt).toBe("2026-12-05T00:00:00Z");
    expect(s.mergeState).toBe("CLEAN");
    expect(stageOf(s)).toBe(Stage.Conflict);
  });

  test.each([
    [{ ci: "pending" as const }, { ci: "pending" }, Stage.Running],
    [{ mergeState: "DIRTY" }, { mergeable: "CONFLICTING" }, Stage.Conflict],
    [{ decision: "CHANGES_REQUESTED" }, { decision: "CHANGES_REQUESTED" }, Stage.Changes],
    [{ botThreads: 2 }, { botThreads: 2 }, Stage.Ready],
    [{ reviewRequested: true }, { reviewRequested: true }, Stage.Ready],
  ])("a layer's %o shows on the summary as %o", (trouble, shown, stage) => {
    const s = summaryOf([bottom, row(2, { mergeState: "BLOCKED", ...trouble })]);

    expect(s).toMatchObject(shown);
    expect(stageOf(s)).toBe(stage);
  });

  test("a stack of green layers stays as its bottom PR", () => {
    expect(stageOf(summaryOf([bottom, middle, top]))).toBe(Stage.Ready);
  });

  test("throws on an empty stack", () => {
    expect(() => summaryOf([])).toThrow("empty stack");
  });
});

describe("foldStacks", () => {
  test("a folded stack is one summary row in its first PR's place, acting as its bottom PR", () => {
    const rows = foldStacks([alone, top, middle, bottom], new Set());

    expect(rows.map((r) => r.number)).toEqual([9, 1]);
    expect(rows[1]?.stack).toMatchObject({ key: bottom.url, size: 3, expanded: false, depth: 0 });
    expect(ownRow(rows[1]!)).toBe(bottom);
    expect(ownRows(rows[1]!)).toEqual([bottom, middle, top]);
    expect(ownRows(alone)).toEqual([alone]);
    expect(prCount(rows[1]!)).toBe(3);
    expect(stackPrefix(rows[1]!)).toBe("▸ 3 ");
  });

  test("an expanded stack shows each layer as itself, bottom first", () => {
    const rows = foldStacks([alone, top, middle, bottom], new Set([bottom.url]));

    expect(rows.map((r) => r.number)).toEqual([9, 1, 2, 3]);
    expect(rows.map(stackPrefix)).toEqual(["", "▾ 3 ", "└ ", "  └ "]);
    expect(rows.map(prCount)).toEqual([1, 1, 1, 1]);
    expect(rows[2]?.mergeState).toBe("BLOCKED");
  });

  test("toggleStack flips one key", () => {
    expect([...toggleStack(new Set(["a"]), "b")]).toEqual(["a", "b"]);
    expect([...toggleStack(new Set(["a", "b"]), "a")]).toEqual(["b"]);
  });
});

describe("views keep a stack together", () => {
  const ui = { selected: 0, offset: 0, height: 20, width: 120, message: "", now: Date.parse("2026-12-06T00:00:00Z") };

  test("@prs: the summary sorts by the stack's state and its layers follow it, whatever their own stage", () => {
    const conflicted = row(4, { branch: "d", base: "main" });
    const layer = row(5, { branch: "e", base: "d", mergeable: "CONFLICTING" });
    const folded = prsView.order(foldStacks([conflicted, layer, alone], new Set()));

    expect(folded.map((r) => r.number)).toEqual([4, 9]);
    expect(stageOf(folded[0]!)).toBe(Stage.Conflict);

    const open = prsView.order(foldStacks([conflicted, layer, alone], new Set([conflicted.url])));

    expect(open.map((r) => r.number)).toEqual([4, 5, 9]);
    const text = prsView.render(prsView.order(foldStacks([bottom, middle, top], new Set())), ui).map(stripAnsi).join("\n");

    expect(text).toContain("▸ 3 pr 1");
    expect(text).toContain("3 open");
  });

  test("@prs: a folded stack's legend offers the bottom PR's keys, not the summary's", () => {
    const conflicting = row(2, { branch: "b", base: "a", mergeable: "CONFLICTING" });
    const text = prsView.render(prsView.order(foldStacks([bottom, conflicting], new Set())), ui).map(stripAnsi).join("\n");

    expect(text).toContain("m merge");
  });

  test("reviews: layers stay under their bottom PR's group", () => {
    const rows = [row(1, { branch: "a", base: "main", group: "team" }), row(2, { branch: "b", base: "a", group: "direct" }), row(7, { group: "direct" })];
    const order = reviewsView.order(foldStacks(rows, new Set([rows[0]!.url])));

    expect(order.map((r) => r.number)).toEqual([7, 1, 2]);
  });
});

describe("the Pull Requests panel", () => {
  test("its badge adds the review count to my PRs' stage counts", () => {
    const prs = { ...badgeFromIcons([{ icon: "A", color: "red" as const, rank: 0 }]), summary: "A1" };
    const reviews = badgeFromIcons([{ icon: "B", color: "green" as const, rank: 5 }, { icon: "B", color: "green" as const, rank: 5 }]);

    expect(prPanelBadge(undefined, reviews)).toBe(reviews);
    expect(prPanelBadge(prs, undefined)).toBe(prs);
    expect(prPanelBadge(prs, badgeFromIcons([]))?.summary).toBe("A1");
    expect(prPanelBadge(prs, reviews)).toMatchObject({ count: 3, summary: `A1 ${ICON.Comments}2` });
  });

  test("splitHeight: both fit, the reviews take the rest; else the smaller keeps what it needs", () => {
    expect(splitHeight(40, { prs: 10, reviews: 8 }, { prs: 6, reviews: 5 }, "prs")).toEqual([10, 30]);
    expect(splitHeight(40, { prs: 30, reviews: 8 }, { prs: 6, reviews: 5 }, "prs")).toEqual([30, 10]);
    expect(splitHeight(40, { prs: 30, reviews: 15 }, { prs: 6, reviews: 5 }, "prs")).toEqual([25, 15]);
    expect(splitHeight(40, { prs: 10, reviews: 50 }, { prs: 6, reviews: 5 }, "prs")).toEqual([10, 30]);
    expect(splitHeight(40, { prs: 50, reviews: 50 }, { prs: 6, reviews: 5 }, "prs")).toEqual([20, 20]);
    expect(splitHeight(8, { prs: 50, reviews: 50 }, { prs: 6, reviews: 5 }, "prs")).toEqual([8, 0]);
    expect(splitHeight(8, { prs: 50, reviews: 50 }, { prs: 6, reviews: 5 }, "reviews")).toEqual([0, 8]);
  });

  test("moveAcross: the cursor crosses from one table into the other at the edges", () => {
    const lengths = { prs: 3, reviews: 2 };

    expect(moveAcross(Action.Down, "prs", 2, lengths)).toEqual({ focus: "reviews", selected: 0 });
    expect(moveAcross(Action.Up, "reviews", 0, lengths)).toEqual({ focus: "prs", selected: 2 });
    expect(moveAcross(Action.Down, "prs", 0, lengths)).toEqual({ focus: "prs", selected: 1 });
    expect(moveAcross(Action.Bottom, "prs", 0, lengths)).toEqual({ focus: "reviews", selected: 1 });
    expect(moveAcross(Action.Top, "reviews", 1, lengths)).toEqual({ focus: "prs", selected: 0 });
    expect(moveAcross(Action.Down, "prs", 2, { prs: 3, reviews: 0 })).toEqual({ focus: "prs", selected: 2 });
  });
});
