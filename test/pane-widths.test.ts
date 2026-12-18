import { describe, expect, test } from "bun:test";
import { activeIsStale, type PaneBox, planHeights, planWidths, sidebarWidth } from "../src/pane-widths";

const box = (id: string, title: string, left: number, width: number, windowWidth = 200): PaneBox => ({ id, window: "@1", windowWidth, title, left, width });

describe("planWidths", () => {
  test("a quarter for the sidebar, the rest split evenly between Claude and the diff", () => {
    // after a window resize tmux left the sidebar at 80, Claude at 88 and the diff at 30
    const steps = planWidths([box("%1", "sidebar", 0, 80), box("%2", "top", 81, 119), box("%3", "w · claude", 81, 88), box("%4", "w · diff", 170, 30)]);
    expect(steps).toEqual([
      { id: "%1", width: 50 },
      { id: "%3", width: 74 },
    ]);
    // 50 + 1 border + 74 + 1 border + 74 = 200: the diff takes what Claude leaves
  });

  test("nothing to do when the widths already hold", () => {
    expect(planWidths([box("%1", "sidebar", 0, 50), box("%3", "w · claude", 51, 74), box("%4", "w · diff", 126, 74)])).toEqual([]);
  });

  test("with no diff beside Claude only the sidebar is set", () => {
    expect(planWidths([box("%1", "sidebar", 0, 10), box("%3", "w · claude", 11, 188)])).toEqual([{ id: "%1", width: 50 }]);
    // a terminal pane under the diff is not a column of its own
    expect(planWidths([box("%1", "sidebar", 0, 50), box("%3", "w · claude", 51, 74), box("%4", "w · diff", 126, 74), box("%5", "w · terminal", 126, 74)])).toEqual([]);
  });

  test("each window is planned by its own width, and one with no sidebar is left alone", () => {
    const steps = planWidths([box("%1", "sidebar", 0, 10, 100), { ...box("%2", "sidebar", 0, 10, 300), window: "@2" }, { ...box("%3", "x", 0, 300, 300), window: "@3" }]);
    expect(steps).toEqual([
      { id: "%1", width: 25 },
      { id: "%2", width: 75 },
    ]);
  });

  test("an odd remainder gives Claude the smaller half", () => {
    // 201 columns: sidebar 50, content 149
    expect(planWidths([box("%1", "sidebar", 0, 50, 201), box("%3", "w · claude", 51, 90, 201), box("%4", "w · diff", 142, 59, 201)])).toEqual([{ id: "%3", width: 74 }]);
  });

  test("a diff that drifted alone still gets Claude's step", () => {
    expect(planWidths([box("%1", "sidebar", 0, 50), box("%3", "w · claude", 51, 74), box("%4", "w · diff", 126, 40)])).toEqual([{ id: "%3", width: 74 }]);
  });

  test("a diff not to the right of Claude, or a sidebar off column 0, is left alone", () => {
    expect(planWidths([box("%1", "sidebar", 0, 50), box("%3", "w · claude", 51, 30), box("%4", "w · diff", 51, 30)])).toEqual([]);
    expect(planWidths([box("%1", "sidebar", 0, 50), box("%3", "w · claude", 126, 30), box("%4", "w · diff", 51, 30)])).toEqual([]);
    expect(planWidths([box("%1", "sidebar", 5, 10)])).toEqual([]);
  });

  test("Claude is set whenever the sidebar moves, even if its measured width looks right", () => {
    expect(planWidths([box("%1", "sidebar", 0, 80), box("%3", "w · claude", 81, 74), box("%4", "w · diff", 156, 44)])).toEqual([
      { id: "%1", width: 50 },
      { id: "%3", width: 74 },
    ]);
  });

  test("a window too narrow to split plans no negative widths", () => {
    expect(planWidths([box("%1", "sidebar", 0, 2, 4), box("%3", "w · claude", 3, 1, 4), box("%4", "w · diff", 5, 1, 4)])).toEqual([{ id: "%1", width: 1 }]);
  });

  test("a window not as wide as the client is left alone until tmux sizes it", () => {
    const stale = [box("%1", "sidebar", 0, 30, 80), box("%3", "w · claude", 31, 20, 80), box("%4", "w · diff", 52, 28, 80)];
    expect(planWidths(stale, 200)).toEqual([]);
    expect(planWidths(stale)).not.toEqual([]);
    expect(planWidths([box("%1", "sidebar", 0, 60, 200)], 200)).toEqual([{ id: "%1", width: 50 }]);
  });

  test("the shown window is stale while its width differs from the client's", () => {
    expect(activeIsStale([{ ...box("%1", "sidebar", 0, 20, 80), active: true }], 200)).toBe(true);
    expect(activeIsStale([{ ...box("%1", "sidebar", 0, 20, 80), active: false }], 200)).toBe(false);
    expect(activeIsStale([{ ...box("%1", "sidebar", 0, 50, 200), active: true }], 200)).toBe(false);
  });

  test("the sidebar share matches tmux's own percentage", () => {
    expect(sidebarWidth(200)).toBe(50);
    expect(sidebarWidth(81)).toBe(20);
  });
});

describe("planHeights", () => {
  const tall = (id: string, title: string, left: number, height: number, want?: number): PaneBox => {
    const pane: PaneBox = { ...box(id, title, left, 50), windowHeight: 60, height };

    if (want !== undefined) pane.wantRows = want;

    return pane;
  };

  const panes = (top: number, turns: number, wantTop?: number, wantTurns?: number) => [tall("%1", "sidebar", 0, 60), tall("%2", "top", 51, top, wantTop), tall("%3", "w · turns", 51, turns, wantTurns), tall("%4", "w · claude", 51, 30)];

  test("the top and turns panels get the rows they asked for, top first, and Claude is left alone to fill the rest", () => {
    expect(planHeights(panes(15, 20, 3, 5))).toEqual([
      { id: "%2", height: 3 },
      { id: "%3", height: 5 },
    ]);
    expect(planHeights(panes(3, 5, 3, 5))).toEqual([]);
  });

  test("before a panel says what it needs it is left as it opened", () => {
    expect(planHeights(panes(16, 21))).toEqual([]);
    expect(planHeights(panes(16, 21, undefined, 5))).toEqual([{ id: "%3", height: 5 }]);
  });

  test("a window with a top panel and no turns panel only sets the top", () => {
    expect(planHeights(panes(15, 20, 3, 5).filter((p) => p.title !== "w · turns"))).toEqual([{ id: "%2", height: 3 }]);
  });

  test("a panel is capped: top at a third of the window, turns at its maximum, and Claude keeps its rows", () => {
    expect(planHeights(panes(3, 6, 40, 40))).toEqual([
      { id: "%2", height: 20 },
      { id: "%3", height: 12 },
    ]);
    // a 30-row window: top at most 10, then 30 - 10 - 8 - 2 = 10 rows left for turns
    const small = panes(3, 6, 40, 40).map((p) => ({ ...p, windowHeight: 30 }));
    expect(planHeights(small)).toEqual([
      { id: "%2", height: 10 },
      { id: "%3", height: 10 },
    ]);
  });

  test("a window not yet as wide as the client, or with no top panel, is left alone", () => {
    expect(planHeights(panes(15, 20, 3, 5), 300)).toEqual([]);
    expect(planHeights(panes(15, 20, 3, 5).filter((p) => p.title !== "top"))).toEqual([]);
  });
});
