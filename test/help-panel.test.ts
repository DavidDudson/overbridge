import { describe, expect, test } from "bun:test";
import type { HelpGroup } from "../src/help-keys";
import { borderLabel, helpKeyStep, helpLines, hitsHelpHint, MIN_PANEL_ROWS, NARROW_INNER, panelRows, renderHelp, scrollHelp } from "../src/help-panel";
import { textWidth } from "../src/term";

const plain = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "").trimEnd();

const groups: HelpGroup[] = [
  { title: "Navigate", entries: [{ key: "j/k", word: "move" }, { key: "1-9", word: "go to workspace" }, { key: "a", word: "next tab" }] },
  { title: "Other", entries: [{ key: "?", word: "this help" }, { key: "q", word: "quit" }] },
];

describe("helpLines", () => {
  test("wide: a header per group, keys flow along a line", () => {
    const lines = helpLines(groups, 60).map(plain);
    expect(lines).toEqual(["Navigate", "j/k move  1-9 go to workspace  a next tab", "Other", "? this help  q quit"]);
  });

  test("wide lines wrap at the width", () => {
    const lines = helpLines(groups, 24).map(plain);

    for (const l of lines) expect(textWidth(l)).toBeLessThanOrEqual(24);
    expect(lines.join("\n")).toContain("a next tab");
  });

  test("exactly at the narrow threshold the keys flow", () => {
    expect(helpLines(groups, NARROW_INNER).map(plain)[1]).toBe("j/k move  1-9 go to workspace");
  });

  test("narrow: one key per line", () => {
    const lines = helpLines(groups, NARROW_INNER - 1).map(plain);
    expect(lines).toEqual(["Navigate", "  j/k move", "  1-9 go to workspace", "  a next tab", "Other", "  ? this help", "  q quit"]);
  });

  test("an empty group is left out", () => {
    expect(helpLines([{ title: "None", entries: [] }], 60)).toEqual([]);
  });
});

describe("panelRows", () => {
  test("closed takes nothing", () => {
    expect(panelRows(false, 40, 30)).toBe(0);
  });

  test("capped at a third of the pane, with a floor", () => {
    expect(panelRows(true, 45, 100)).toBe(15);
    expect(panelRows(true, 6, 100)).toBe(MIN_PANEL_ROWS);
  });

  test("short content takes only what it needs, plus the divider and title", () => {
    expect(panelRows(true, 60, 5)).toBe(7);
  });
});

describe("scrollHelp", () => {
  test("stays inside the content", () => {
    expect(scrollHelp(0, -1, 20, 8)).toBe(0);
    expect(scrollHelp(0, 3, 20, 8)).toBe(3);
    expect(scrollHelp(14, 5, 20, 8)).toBe(14);
    expect(scrollHelp(0, 5, 3, 8)).toBe(0);
  });
});

describe("renderHelp", () => {
  const lines = Array.from({ length: 10 }, (_, i) => `line ${i}`);

  test("a divider, a title that offers scrolling, then the content from the offset", () => {
    const rows = renderHelp(lines, 2, 6, 36).map(plain);
    expect(rows).toHaveLength(6);
    expect(rows[0]).toMatch(/^├─+┤$/);
    expect(rows[1]).toContain("Hotkeys · j/k scroll · ? close");
    expect(rows[2]).toContain("line 2");
    expect(rows[5]).toContain("line 5");

    for (const r of renderHelp(lines, 2, 6, 36)) expect(textWidth(r.replace(/\x1b\[[0-9;]*m/g, ""))).toBe(36);
  });

  test("content that fits does not offer scrolling and is padded to the panel", () => {
    const rows = renderHelp(["only"], 0, 5, 30).map(plain);
    expect(rows[1]).not.toContain("scroll");
    expect(rows).toHaveLength(5);
  });

  test("closed draws nothing", () => {
    expect(renderHelp(lines, 0, 0, 30)).toEqual([]);
  });
});

describe("the border hint", () => {
  test("label is the hint, then the version", () => {
    expect(borderLabel("v1")).toBe("? keys · v1");
    expect(borderLabel("")).toBe("? keys");
  });

  test("a click on the hint in the bottom row hits; anywhere else does not", () => {
    expect(hitsHelpHint(3, 19, 20)).toBe(true);
    expect(hitsHelpHint(9, 19, 20)).toBe(true);
    expect(hitsHelpHint(15, 19, 20)).toBe(false);
    expect(hitsHelpHint(3, 18, 20)).toBe(false);
    expect(hitsHelpHint(1, 19, 20)).toBe(false);
    expect(hitsHelpHint(2, 19, 20)).toBe(true);
    expect(hitsHelpHint(9, 19, 20)).toBe(true);
    expect(hitsHelpHint(10, 19, 20)).toBe(false);
  });
});

describe("helpKeyStep", () => {
  const key = (k: string) => ({ kind: "key", key: k }) as const;
  const click = (col: number, row: number) => ({ kind: "click", col, row }) as const;

  test("? toggles whether open or not", () => {
    expect(helpKeyStep(false, key("?"), 20)).toEqual({ kind: "toggle" });
    expect(helpKeyStep(true, key("?"), 20)).toEqual({ kind: "toggle" });
  });

  test("a click on the hint toggles; any other click passes", () => {
    expect(helpKeyStep(false, click(4, 19), 20)).toEqual({ kind: "toggle" });
    expect(helpKeyStep(true, click(4, 5), 20)).toEqual({ kind: "pass" });
  });

  test("open: Esc closes, j/k and arrows scroll", () => {
    expect(helpKeyStep(true, key("escape"), 20)).toEqual({ kind: "close" });
    expect(helpKeyStep(true, key("j"), 20)).toEqual({ kind: "scroll", delta: 1 });
    expect(helpKeyStep(true, key("down"), 20)).toEqual({ kind: "scroll", delta: 1 });
    expect(helpKeyStep(true, key("k"), 20)).toEqual({ kind: "scroll", delta: -1 });
    expect(helpKeyStep(true, key("up"), 20)).toEqual({ kind: "scroll", delta: -1 });
    expect(helpKeyStep(true, key("5"), 20)).toEqual({ kind: "pass" });
  });

  test("closed: Esc, j and k pass to the sidebar's own keys", () => {
    for (const k of ["escape", "j", "k", "down"]) expect(helpKeyStep(false, key(k), 20)).toEqual({ kind: "pass" });
  });
});
