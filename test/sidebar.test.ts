import { withCard } from "./helpers/state-card";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { type MuxExec, tmuxMux } from "../src/mux";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentStateFile, GLYPHS, glyphFor, readAgentState, UNKNOWN_GLYPH } from "../src/agent-state";
import { Motion, sidebarMotion, sidebarWidth } from "../src/config";
import { animate, BUSY_FRAMES, busyFrame, FRAME_MS } from "../src/sidebar-motion";
import { SIDEBAR_WIDTH } from "../src/layout";
import { metaDir, reposFile } from "../src/paths";
import { BusyVerb, bodyRowsFor, KILL_KEY, killStep, KillStepKind, clampScroll, commitDigit, EMPTY_PROMPT, type Entry, entryAt, entryHeight, entryHeights, entryLines, type Footer, FooterKind, footerRow, footerToDraw, footerRows, IDLE_FOOTER, parseStart, pinnedCount, pinnedRowsFor, renderSidebar, finishedRow, finishedRows, finishedText, runFreeze, runStart, scrollFor, Section, sidebarLabel, StartPlanKind, clickTab, stepFor, stripConventional, switchTab, targetFor, travelTab, visitTab, withCounts, wrapText } from "../src/sidebar";
import { promptInput, PromptStepKind } from "../src/prompt";
import { readHistory, Travel, writeHistory } from "../src/sidebar-history";
import { CleanupCause, CleanupOutcome, type CleanupRecord, PrFate } from "../src/cleanup-log";
import { Stage } from "../src/progress";
import type { Finished } from "../src/child";
import { type Input, textWidth } from "../src/term";

const WINDOWS = "@1|||w1\n@2|||w2\n@3|||w3";
const tmux = (exec: MuxExec) => tmuxMux(exec, { session: "s", env: { TMUX: "1" } });

const entry = (tab: string, glyph = "○", label = tab, section: Section = Section.Workspaces): Entry => ({ tab, section, glyph, label });
const key = (k: string): Input => ({ kind: "key", key: k });
const list = Array.from({ length: 12 }, (_, i) => entry(`w${i + 1}`));

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-sidebar-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("entry cards", () => {
  test("title line has key, glyph and label; status line the state; current is inverse", () => {
    const [title, sub] = entryLines({ ...entry("a", "●", "12 Add dark mode"), state: "waiting" }, 0, false, 22);
    expect(title!.replace(/\x1b\[[0-9;]*m/g, "").trimEnd()).toBe("⌥1 ● 12 Add dark mode");
    expect(title!).toContain("\x1b[33m");
    expect(sub!).toContain("needs input");
    expect(sub!).toContain("\x1b[33m");
    expect(entryLines(entry("b"), 1, true, 12)[0]).toBe("\x1b[7m⌥2 ○ b      \x1b[0m");
  });

  test("a card with open proposals says how many and which key opens the review", () => {
    const [, sub] = entryLines({ ...entry("a"), state: "waiting", proposals: 3, tool: "AskUserQuestion" }, 0, false, 60);
    expect(sub!.replace(/\x1b\[[0-9;]*m/g, "")).toContain("needs input · 3 proposals · R to review");
  });

  test("the first nine entries show their Alt key, the rest their two-digit number", () => {
    expect(entryLines(entry("x"), 8, false, 10)[0]!.startsWith("⌥9 ")).toBe(true);
    expect(entryLines(entry("x"), 9, false, 10)[0]!.startsWith("10 ")).toBe(true);
    expect(entryLines(entry("x"), 11, false, 10)[0]!.startsWith("12 ")).toBe(true);
  });

  test("a frame fits the height and width exactly, with a card per entry and the limits inside", () => {
    const rows = renderSidebar(list, 0, { offset: 0, height: 20, width: 30, limits: undefined, now: 0 });
    expect(rows).toHaveLength(20);

    for (const r of rows) expect(textWidth(r.replace(/\x1b\[[0-9;]*m/g, ""))).toBe(30);
    expect(rows[0]).toContain("Workspaces");
    expect(rows.at(-1)).toContain("╰");
    expect(rows.join("\n")).toContain("Hourly");
  });

  test("the `? keys` hint and the version sit in the bottom-left corner", () => {
    const plain = (r: string) => r.replace(/\x1b\[[0-9;]*m/g, "");
    const last = plain(renderSidebar(list, 0, { offset: 0, height: 20, width: 30, limits: undefined, now: 0, version: "v1.2.3" }).at(-1)!);
    expect(last.startsWith("╰─ ? keys · v1.2.3 ─")).toBe(true);
    expect(textWidth(last)).toBe(30);
    expect(plain(renderSidebar(list, 0, { offset: 0, height: 20, width: 30, limits: undefined, now: 0 }).at(-1)!).startsWith("╰─ ? keys ─")).toBe(true);
  });

  test("an open help panel takes rows from the list, above the bottom border", () => {
    const plain = (r: string) => r.replace(/\x1b\[[0-9;]*m/g, "");
    const help = ["├" + "─".repeat(28) + "┤", "│ Hotkeys                    │", "│ j/k move                   │"];
    const rows = renderSidebar(list, 0, { offset: 0, height: 20, width: 30, limits: undefined, now: 0, version: "", footer: IDLE_FOOTER, view: {}, help }).map(plain);
    expect(rows).toHaveLength(20);
    expect(rows.slice(-4, -1)).toEqual(help);
    expect(rows.at(-1)).toContain("? keys");
    expect(bodyRowsFor(20, 0, 0, 3)).toBe(bodyRowsFor(20) - 3);
  });

  test("the selected card stays visible when the panel shrinks the list", () => {
    const heights = Array(list.length).fill(2);
    const rows = bodyRowsFor(12, 0, 0, 4);
    expect(scrollFor(5, 0, heights, rows)).toBeGreaterThan(0);
    expect(heights.slice(scrollFor(5, 0, heights, rows), 6).reduce((n, h) => n + h, 0)).toBeLessThanOrEqual(rows);
  });

  test("a window starts at the offset", () => {
    const rows = renderSidebar(list, 3, { offset: 3, height: 12, width: 30, limits: undefined, now: 0 });
    expect(rows[1]).toContain("⌥4 ");
  });
});

const root = entry("@root", "○", "Orchestrator", Section.Orchestration);
const withRoot = [root, ...list];
const plain = (rows: string[]) => rows.map((r) => r.replace(/\x1b\[[0-9;]*m/g, ""));

describe("orchestration frame", () => {

  test("draws above Workspaces with no number or glyph, and the workspaces number from ⌥1 under it", () => {
    const rows = plain(renderSidebar(withRoot, 0, { offset: 2, height: 20, width: 30, limits: undefined, now: 0 }));
    expect(rows).toHaveLength(20);
    expect(rows[0]).toContain("Orchestration");
    expect(rows[1]).toBe("│ Orchestrator               │");
    expect(rows[2]).toMatch(/^╰─+╯$/);
    expect(rows[3]).toContain("Workspaces");
    expect(rows[4]).toContain("⌥3 ○ w3");
  });

  test("the Orchestrator is one line: its name, then its state and last turn, with no symbol", () => {
    const done: Entry = { ...root, state: "done", since: Date.now() - 4 * 60_000, receipt: { ms: 134_000, edits: 3, errors: 0 } };
    const lines = entryLines(done, 0, false, 70, {});
    expect(lines).toHaveLength(1);
    expect(entryHeight(done, 0, 70)).toBe(1);
    expect(plain(lines)[0]!.trimEnd()).toBe("Orchestrator  4m finished · last turn 2m14s · 3 edits");
    expect(lines[0]).toContain("\x1b[32m");
  });

  test("the Orchestrator drops its last turn while busy and draws inverse when selected", () => {
    const busy: Entry = { ...root, state: "busy", since: Date.now(), receipt: { ms: 134_000, edits: 3, errors: 0 } };
    expect(plain(entryLines(busy, 0, false, 70))[0]).not.toContain("last turn");
    expect(entryLines({ ...root, state: "done" }, 0, true, 70)[0]).toContain("\x1b[7m");
  });

  test("a list tab with nothing listed is one row", () => {
    expect(entryLines(entry("@perf", "○", "Stats", Section.Orchestration), 0, false, 30)).toHaveLength(1);
  });

  test("a digit past the workspace count goes nowhere", () => {
    expect(stepFor(key("9"), 0, { offset: 0, heights: Array(4).fill(2), rows: 10, pinned: 1 })).toEqual({ target: undefined, pending: "" });
  });

  test("a list tab shows its name and badge on one row, with no number or glyph", () => {
    const tickets: Entry = { ...entry("@work", "○", "Tickets 1", Section.Orchestration), badge: { count: 1, icons: [{ icon: "🟢", color: "green", rank: 0 }] } };
    const lines = plain(entryLines(tickets, 0, false, 30));
    expect(lines).toHaveLength(1);
    expect(lines[0]!.trimEnd()).toBe("Tickets 1  🟢");
  });
});

describe("one line at every width", () => {
  const tab = (over: Partial<Entry>): Entry => ({ ...entry("@prs", "○", "Pull Requests", Section.Orchestration), ...over });
  const busy = Date.now();

  const cases: [string, Entry][] = [
    ["a pane tab with a badge", tab({ state: "busy", since: busy, badge: { count: 2, icons: [{ icon: "🟢", color: "green", rank: 0 }] } })],
    ["a fault", tab({ fault: "worker exited\nstack trace" })],
    ["the Orchestrator with counters", { ...root, state: "done", since: busy - 4 * 60_000, counts: { watching: 2, needsYou: 1, kinds: [["plan", 1]] }, receipt: { ms: 134_000, edits: 3, errors: 0 } }],
  ];

  for (const [name, e] of cases) {
    for (const width of [8, 14, 20, 30, 50, 80]) {
      test(`${name} is one row within ${width} columns`, () => {
        const lines = entryLines(e, -1, false, width);
        expect(lines).toHaveLength(1);
        expect(entryHeight(e, -1, width)).toBe(1);
        expect(textWidth(plain(lines)[0]!)).toBeLessThanOrEqual(width);
        expect(textWidth(plain(entryLines(e, -1, true, width))[0]!)).toBeLessThanOrEqual(width);
      });
    }
  }

  test("a fault is a coloured marker and short text on the same row", () => {
    const line = entryLines(cases[1]![1], -1, false, 60)[0]!;
    expect(plain([line])[0]!.trimEnd()).toBe("Pull Requests  ✗ worker exited");
    expect(line).toContain("\x1b[31m");
  });

  test("narrow width drops the lowest priority first: receipt, counters, badge, state, then cuts to the name", () => {
    const e: Entry = { ...root, state: "done", since: busy - 4 * 60_000, counts: { watching: 2, needsYou: 1, kinds: [["plan", 1]] }, receipt: { ms: 134_000, edits: 3, errors: 0 } };
    const at = (w: number) => plain(entryLines(e, -1, false, w))[0]!.trimEnd();
    expect(at(100)).toContain("last turn");
    expect(at(60)).toContain("2 watching");
    expect(at(80)).toContain("1 need you (1 plan)");
    expect(at(60)).not.toContain("last turn");
    expect(at(26)).toBe("Orchestrator  4m finished");
    expect(at(14)).toBe("Orchestrator");
  });

  test("a first segment with room for at least four columns is cut, with less it is dropped", () => {
    const e: Entry = { ...root, state: "done", since: busy - 4 * 60_000, counts: { watching: 2, needsYou: 1, kinds: [["plan", 1]] } };
    const at = (w: number) => plain(entryLines(e, -1, false, w))[0]!.trimEnd();
    expect(at(20)).toBe("Orchestrator  4m fi…");
    expect(at(18)).toBe("Orchestrator  4m …");
    expect(at(17)).toBe("Orchestrator");
  });

  test("heights are one for every orchestration entry, so the frame is its cards plus borders", () => {
    const heights = entryHeights([...cases.map(([, e]) => e), ...list], 30);
    expect(heights.slice(0, cases.length)).toEqual(Array(cases.length).fill(1));
    expect(pinnedRowsFor(heights, cases.length)).toBe(cases.length + 2);
  });

  test("a click on each orchestration row picks that card", () => {
    const heights = entryHeights([...cases.map(([, e]) => e), ...list], 30);

    for (let i = 0; i < cases.length; i++) {
      expect(targetFor({ kind: "click", col: 3, row: 1 + i }, cases.length + 2, { offset: 0, heights, rows: 10, pinned: cases.length })).toBe(i);
    }
  });
});

describe("orchestration frame: entries and clicks", () => {
  test("withCounts counts watched and needs-you workspaces on the Orchestrator only", () => {
    const stats = entry("@perf", "○", "Stats", Section.Orchestration);
    const out = withCounts([root, stats, entry("w", "○", "w", Section.Watching), withCard({ ...entry("x"), state: "waiting" }), withCard({ ...entry("z"), state: "waiting" }), entry("y")]);
    expect(out[0]!.counts).toEqual({ watching: 1, needsYou: 2, kinds: [["permission", 2]] });
    expect(out[1]!.counts).toBeUndefined();
  });

  test("the selected orchestration fault reaches the footer only when nothing else does", () => {
    expect(footerToDraw(IDLE_FOOTER, undefined, undefined, "boom")).toEqual({ kind: FooterKind.Error, message: "boom" });
    expect(footerToDraw(IDLE_FOOTER, undefined, "poll", "boom")).toEqual({ kind: FooterKind.Error, message: "poll" });
    expect(footerToDraw(EMPTY_PROMPT, undefined, undefined, "boom")).toBe(EMPTY_PROMPT);
  });

  test("the current entry is inverse in either frame", () => {
    expect(renderSidebar(withRoot, 0, { offset: 0, height: 20, width: 30, limits: undefined, now: 0 })[1]).toContain("\x1b[7m");
    expect(renderSidebar(withRoot, 1, { offset: 0, height: 20, width: 30, limits: undefined, now: 0 })[1]).not.toContain("\x1b[7m");
    expect(renderSidebar(withRoot, 1, { offset: 0, height: 20, width: 30, limits: undefined, now: 0 })[5]).toContain("\x1b[7m");
  });

  test("no orchestration entries, no frame", () => {
    expect(plain(renderSidebar(list, 0, { offset: 0, height: 20, width: 30, limits: undefined, now: 0 }))[0]).toContain("Workspaces");
  });

  test("a click picks a pinned card, or a workspace card through the offset; borders pick nothing", () => {
    const h = Array(withRoot.length).fill(2);
    const rows = bodyRowsFor(20, pinnedRowsFor(h, 1));
    expect(rows).toBe(11);
    const click = (row: number, current = 3) => targetFor({ kind: "click", col: 3, row }, current, { offset: 2, heights: h, rows, pinned: 1 });
    expect(click(0)).toBeUndefined();
    expect(click(1)).toBe(0);
    expect(click(2)).toBe(0);
    expect(click(3)).toBeUndefined();
    expect(click(4)).toBeUndefined();
    expect(click(5, 0)).toBe(3);
    expect(click(7, 0)).toBe(4);
  });

  test("keys step and jump across both frames", () => {
    const h = Array(withRoot.length).fill(2);
    expect(targetFor(key("up"), 1, { offset: 0, heights: h, rows: 10, pinned: 1 })).toBe(0);
    expect(targetFor(key("down"), 0, { offset: 0, heights: h, rows: 10, pinned: 1 })).toBe(1);
    expect(stepFor(key("1"), 4, { offset: 0, heights: h, rows: 10, pinned: 1 })).toEqual({ pending: "1" });
    expect(stepFor(key("3"), 0, { offset: 0, heights: h, rows: 10, pinned: 1 })).toEqual({ target: 3, pending: "" });
    expect(stepFor(key("2"), 0, { offset: 0, heights: h, rows: 10, pinned: 1 }, "1")).toEqual({ target: 12, pending: "" });
    expect(commitDigit("1", withRoot, withRoot[4]!.tab, withRoot[4]!.tab)).toBe(1);
  });

  test("pinnedCount counts the orchestration entries", () => {
    expect(pinnedCount(withRoot)).toBe(1);
    expect(pinnedCount(list)).toBe(0);
  });
});

describe("scrolling", () => {
  const h12 = Array(12).fill(2);
  test("keeps the selected entry visible", () => {
    expect(scrollFor(2, 0, h12, 10)).toBe(0);
    expect(scrollFor(7, 0, h12, 10)).toBe(3);
    expect(scrollFor(1, 4, h12, 10)).toBe(1);
  });

  test("taller cards scroll sooner", () => {
    expect(scrollFor(3, 0, [3, 3, 3, 3], 8)).toBe(2);
  });

  test("clamps to the list", () => {
    expect(clampScroll(9, h12, 10)).toBe(7);
    expect(clampScroll(3, Array(4).fill(2), 20)).toBe(0);
  });

  test("entryAt maps cards of any height through the offset, skipping the border and the footer", () => {
    expect(entryAt(0, 0, [3, 2, 2], 20)).toBeUndefined();
    expect(entryAt(1, 0, [3, 2, 2], 20)).toBe(0);
    expect(entryAt(3, 0, [3, 2, 2], 20)).toBe(0);
    expect(entryAt(4, 0, [3, 2, 2], 20)).toBe(1);
    expect(entryAt(6, 0, [3, 2, 2], 20)).toBe(2);
    expect(entryAt(8, 0, [3, 2, 2], 20)).toBeUndefined();
    expect(entryAt(1, 1, [3, 2, 2], 20)).toBe(1);
    expect(entryAt(5, 0, [3, 2, 2], 4)).toBeUndefined();
  });
});

describe("wrapping", () => {
  test("wraps at spaces and splits over-long words", () => {
    expect(wrapText("add the thing now", 9)).toEqual(["add the", "thing now"]);
    expect(wrapText("abcdefghij", 4)).toEqual(["abcd", "efgh", "ij"]);
    expect(wrapText("", 4)).toEqual([""]);
  });

  test("a long title wraps under its text, the status line last", () => {
    const lines = entryLines(entry("add a rather long title here"), 0, false, 20).map((l) => l.replace(/\x1b\[[0-9;]*m/g, ""));
    expect(lines.length).toBeGreaterThan(2);

    for (const l of lines) expect(textWidth(l)).toBe(20);
    expect(lines[0]!.startsWith("⌥1 ")).toBe(true);
    expect(lines[1]!.startsWith("   ")).toBe(true);
  });
});

describe("targetFor", () => {
  const h = Array(12).fill(2);
  test("up/down and j/k step without wrapping", () => {
    expect(targetFor(key("down"), 2, { offset: 0, heights: h, rows: 20 })).toBe(3);
    expect(targetFor(key("j"), 2, { offset: 0, heights: h, rows: 20 })).toBe(3);
    expect(targetFor(key("up"), 2, { offset: 0, heights: h, rows: 20 })).toBe(1);
    expect(targetFor(key("k"), 2, { offset: 0, heights: h, rows: 20 })).toBe(1);
    expect(targetFor(key("up"), 0, { offset: 0, heights: h, rows: 20 })).toBeUndefined();
    expect(targetFor(key("down"), 11, { offset: 0, heights: h, rows: 20 })).toBeUndefined();
  });

  test("a click picks the row under it, through the scroll offset", () => {
    expect(targetFor({ kind: "click", col: 3, row: 3 }, 0, { offset: 4, heights: h, rows: 20 })).toBe(5);
    expect(targetFor({ kind: "click", col: 3, row: 40 }, 0, { offset: 0, heights: h, rows: 20 })).toBeUndefined();
  });

  test("other keys do nothing", () => {
    expect(targetFor(key("x"), 0, { offset: 0, heights: h, rows: 20 })).toBeUndefined();
  });
});

describe("stepFor", () => {
  const h14 = Array(14).fill(2);
  const h4 = Array(4).fill(2);

  test("a digit no two-digit tab starts with jumps at once; out of range or the current tab does nothing", () => {
    expect(stepFor(key("5"), 0, { offset: 0, heights: h14, rows: 20 })).toEqual({ target: 4, pending: "" });
    expect(stepFor(key("9"), 0, { offset: 0, heights: h4, rows: 20 }).target).toBeUndefined();
    expect(stepFor(key("1"), 0, { offset: 0, heights: h4, rows: 20 })).toEqual({ target: undefined, pending: "" });
    expect(stepFor(key("0"), 0, { offset: 0, heights: h14, rows: 20 })).toEqual({ pending: "" });
  });

  test("a digit that could start a two-digit tab is held", () => {
    expect(stepFor(key("1"), 3, { offset: 0, heights: Array(10).fill(2), rows: 20 })).toEqual({ pending: "1" });
    expect(stepFor(key("1"), 3, { offset: 0, heights: Array(9).fill(2), rows: 20 })).toEqual({ target: 0, pending: "" });
  });

  test("a second digit picks the two-digit tab, or the held digit's own tab past the end", () => {
    expect(stepFor(key("2"), 0, { offset: 0, heights: h14, rows: 20, pinned: 0 }, "1")).toEqual({ target: 11, pending: "" });
    expect(stepFor(key("0"), 0, { offset: 0, heights: h14, rows: 20, pinned: 0 }, "1")).toEqual({ target: 9, pending: "" });
    expect(stepFor(key("7"), 3, { offset: 0, heights: h14, rows: 20, pinned: 0 }, "1")).toEqual({ target: 0, pending: "" });
  });

  test("any other input drops the held digit", () => {
    expect(stepFor(key("down"), 0, { offset: 0, heights: h14, rows: 20, pinned: 0 }, "1")).toEqual({ target: 1, pending: "" });
    expect(stepFor(key("x"), 0, { offset: 0, heights: h14, rows: 20, pinned: 0 }, "1").pending).toBe("");
  });

  test("←/h and →/l travel the history", () => {
    expect(stepFor(key("left"), 0, { offset: 0, heights: h14, rows: 20, pinned: 0 }, "1")).toEqual({ travel: Travel.Back, pending: "" });
    expect(stepFor(key("h"), 0, { offset: 0, heights: h14, rows: 20 }).travel).toBe(Travel.Back);
    expect(stepFor(key("right"), 0, { offset: 0, heights: h14, rows: 20 }).travel).toBe(Travel.Forward);
    expect(stepFor(key("l"), 0, { offset: 0, heights: h14, rows: 20 }).travel).toBe(Travel.Forward);
  });
});

describe("commitDigit", () => {
  test("goes to the held digit's tab while this tab has focus", () => {
    expect(commitDigit("1", list, "w3", "w3")).toBe(0);
  });

  test("drops the digit when another tab has focus, or nothing is held", () => {
    expect(commitDigit("1", list, "w3", "w5")).toBeUndefined();
    expect(commitDigit("1", list, "w3", undefined)).toBeUndefined();
    expect(commitDigit("", list, "w3", "w3")).toBeUndefined();
  });
});

describe("agent state", () => {
  test("glyphs for known states, a dot for none", () => {
    expect(glyphFor("busy")).toBe("󰓦");
    expect(glyphFor("waiting")).toBe("󰋗");
    expect(glyphFor("bg")).toBe("󰔟");
    expect(glyphFor(undefined)).toBe(UNKNOWN_GLYPH);
  });

  test("reads the recorded state, ignoring junk", () => {
    expect(readAgentState("w1")).toBeUndefined();
    mkdirSync(join(metaDir(), "agent"), { recursive: true });
    writeFileSync(agentStateFile("w1"), JSON.stringify({ state: "waiting", at: Date.now() }));
    expect(readAgentState("w1")).toBe("waiting");
    writeFileSync(agentStateFile("w1"), JSON.stringify({ state: "nonsense" }));
    expect(readAgentState("w1")).toBeUndefined();
    writeFileSync(agentStateFile("w1"), "not json");
    expect(readAgentState("w1")).toBeUndefined();
  });
});

describe("click switches tab and focuses Claude", () => {
  const h = Array(12).fill(2);
  const click = (row: number): Input => ({ kind: "click", col: 3, row });

  test("stepFor reports the clicked entry, the current one too", () => {
    expect(stepFor(click(3), 0, { offset: 4, heights: h, rows: 20 })).toEqual({ target: 5, clicked: 5, pending: "" });
    expect(stepFor(click(1), 0, { offset: 0, heights: h, rows: 20 }).clicked).toBe(0);
    expect(stepFor(click(1), 0, { offset: 0, heights: h, rows: 20 }).target).toBeUndefined();
    expect(stepFor(click(40), 0, { offset: 0, heights: h, rows: 20 }).clicked).toBeUndefined();
    expect(stepFor(key("down"), 0, { offset: 0, heights: h, rows: 20 }).clicked).toBeUndefined();
  });

  test("with pinned rows, a click maps to the right frame and the current pinned tab still reports clicked", () => {
    // heights 2 each, 2 pinned: pinned frame rows 0..5, body below
    const pinnedHit = stepFor(click(1), 5, { offset: 0, heights: h, rows: 20, pinned: 2 });
    expect(pinnedHit.clicked).toBe(0);
    expect(pinnedHit.target).toBe(0);
    const current = stepFor(click(1), 0, { offset: 0, heights: h, rows: 20, pinned: 2 });
    expect(current.clicked).toBe(0);
    expect(current.target).toBeUndefined();
    const body = stepFor(click(8), 0, { offset: 2, heights: h, rows: 20, pinned: 2 });
    expect(body.clicked).toBeGreaterThanOrEqual(2);
    expect(body.target).toBe(body.clicked);
  });

  const fakeTmux = (calls: string[][]) =>
    tmux((c) => {
      calls.push(c);

      if (c[1] === "list-windows") return { ok: true, stdout: WINDOWS };

      return c[1] === "list-panes" ? { ok: true, stdout: "%5|||w2|||w2 · claude|||0" } : { ok: true, stdout: "" };
    });

  test("goes to the tab, then focuses its Claude pane", () => {
    const calls: string[][] = [];
    const mux = fakeTmux(calls);
    expect(clickTab("w1", "w2", mux)).toBe(true);
    expect(calls).toContainEqual(["tmux", "select-window", "-t", "@2"]);
    expect(calls.at(-1)).toEqual(["tmux", "select-pane", "-t", "%5"]);
  });

  test("a click on the current tab does nothing, so the sidebar keeps focus", () => {
    const calls: string[][] = [];
    expect(clickTab("w2", "w2", fakeTmux(calls))).toBe(true);
    expect(calls).toEqual([]);
  });

  test("a failed switch does not focus anything", () => {
    const calls: string[][] = [];

    const mux = tmux((c) => {
      calls.push(c);

      return { ok: false, stdout: "" };
    });

    expect(clickTab("w1", "w2", mux)).toBe(false);

    expect(calls.some((c) => c.includes("select-pane"))).toBe(false);
  });
});

describe("switchTab", () => {
  test("goes to the tab, then focuses its sidebar when known", () => {
    const calls: string[][] = [];

    const record = tmux((c) => {
      calls.push(c);

      return { ok: true, stdout: WINDOWS };
    });

    const moves = () => calls.filter((c) => c[1] !== "list-windows");

    expect(switchTab("w2", record)).toBe(true);
    expect(moves()).toEqual([["tmux", "select-window", "-t", "@2"]]);

    mkdirSync(join(metaDir(), "sidebars"), { recursive: true });
    writeFileSync(join(metaDir(), "sidebars", "w2"), "7\n");
    calls.length = 0;
    switchTab("w2", record);
    expect(moves()).toEqual([["tmux", "select-window", "-t", "@2", ";", "select-pane", "-t", "7"]]);
  });

  test("fails only when the tab switch fails, not when its sidebar already has focus", () => {
    mkdirSync(join(metaDir(), "sidebars"), { recursive: true });
    writeFileSync(join(metaDir(), "sidebars", "w2"), "7\n");
    expect(switchTab("w2", tmux((c) => ({ ok: !c.includes("select-pane"), stdout: WINDOWS })))).toBe(true);
    expect(switchTab("w2", tmux(() => ({ ok: false, stdout: "" })))).toBe(false);
  });
});

describe("switching with history", () => {
  const ok = tmux(() => ({ ok: true, stdout: WINDOWS }));
  const fail = tmux(() => ({ ok: false, stdout: "" }));

  test("a visit records the tab left, and ← then → walk back and forward", () => {
    expect(visitTab("w1", "w2", ok)).toBe(true);
    expect(visitTab("w2", "w3", ok)).toBe(true);
    expect(readHistory()).toEqual({ back: ["w1", "w2"], forward: [] });
    expect(travelTab("w3", Travel.Back, list, ok)).toBe(true);
    expect(readHistory()).toEqual({ back: ["w1"], forward: ["w3"] });
    expect(travelTab("w2", Travel.Forward, list, ok)).toBe(true);
    expect(readHistory()).toEqual({ back: ["w1", "w2"], forward: [] });
  });

  test("a failed switch leaves the history as it was", () => {
    writeHistory({ back: ["w1"], forward: [] });
    expect(visitTab("w2", "w3", fail)).toBe(false);
    expect(travelTab("w2", Travel.Back, list, fail)).toBe(false);
    expect(readHistory()).toEqual({ back: ["w1"], forward: [] });
  });

  test("travel with nowhere to go does not switch", () => {
    const calls: string[][] = [];

    expect(
      travelTab(
        "w1",
        Travel.Back,
        list,
        tmux((c) => {
          calls.push(c);

          return { ok: true, stdout: WINDOWS };
        }),
      ),
    ).toBe(false);

    expect(calls).toEqual([]);
  });
});

describe("sidebar width", () => {
  test("defaults, reads the global config, and rejects nonsense", () => {
    expect(sidebarWidth()).toBe(SIDEBAR_WIDTH);
    writeFileSync(reposFile(), "[sidebar]\nwidth = 36\n");
    expect(sidebarWidth()).toBe(36);
    writeFileSync(reposFile(), "[sidebar]\nwidth = 3\n");
    expect(() => sidebarWidth()).toThrow("sidebar.width must be an integer from 12 to 200");
    writeFileSync(reposFile(), '[sidebar]\nwidth = "wide"\n');
    expect(() => sidebarWidth()).toThrow("sidebar.width");
  });

});

describe("sidebarLabel", () => {
  test("drops the item id and a conventional prefix", () => {
    expect(sidebarLabel("w1", { headline: "ENG-12 feat(top): add dark mode", title: "feat(top): add dark mode" })).toBe("add dark mode");
    expect(sidebarLabel("w1", { headline: "12 Fix!: login loop" })).toBe("login loop");
    expect(sidebarLabel("w1", { title: "Refactor the parser" })).toBe("Refactor the parser");
  });
  test("falls back to the workspace name without a title, and keeps a title that is only a prefix", () => {
    expect(sidebarLabel("w1", {})).toBe("w1");
    expect(sidebarLabel("w1", { headline: "12" })).toBe("w1");
    expect(stripConventional("fix:")).toBe("fix:");
  });
});

describe("stacked PRs on a card", () => {
  const stacked: Entry = { ...entry("a", "●", "12 Add dark mode"), state: "busy", stacks: [{ prs: [11, 12, 13], current: 12 }] };

  test("a three-layer stack is one line, bottom to top, the claimed layer in brackets", () => {
    const rows = entryLines(stacked, 0, false, 30);
    expect(rows).toHaveLength(entryHeight(stacked, 0, 30));
    expect(rows.at(-1)).toContain("stack 11·[12]·13");
    expect(entryLines(entry("a"), 0, false, 30)).toHaveLength(entryHeight(entry("a"), 0, 30));
    expect(entryHeight(stacked, 0, 30)).toBe(entryHeight(entry("a", "●", "12 Add dark mode"), 0, 30) + 1);
  });

  test("each layer shows the group its PR has reached", () => {
    const rows = entryLines({ ...stacked, stacks: [{ prs: [11, 12, 13], current: 12, reached: { 11: "●", 12: "◑", 13: "◔" } }] }, 0, false, 40);
    expect(rows.at(-1)).toContain("stack 11●·[12]◑·13◔");
  });

  test("the selected card keeps the stack line inside its inverse block", () => {
    const rows = entryLines(stacked, 0, true, 30);
    expect(rows.every((r) => r.startsWith("\x1b[7m"))).toBe(true);
  });
});

describe("new workspace prompt", () => {
  const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

  const type = (text: string, start = { text: "" }) =>
    [...text].reduce((p, ch) => {
      const step = promptInput(p, key(ch));

      if (step.kind !== PromptStepKind.Edit) throw new Error(`unexpected ${step.kind} on '${ch}'`);

      return step.prompt;
    }, start);

  test("an idle footer takes no row: only the two limit rows sit above the bottom border", () => {
    const rows = renderSidebar(list, 0, { offset: 0, height: 20, width: 60, limits: undefined, now: 0 }).map(strip);
    expect(rows.at(-3)).toContain("Hourly");
    expect(rows.at(-2)).toContain("Weekly");
    expect(rows).toHaveLength(20);
  });

  test("a prompt takes one row under the limits and the frame keeps its height", () => {
    const rows = renderSidebar(list, 0, { offset: 0, height: 20, width: 60, limits: undefined, now: 0, version: "", footer: EMPTY_PROMPT }).map(strip);
    expect(rows.at(-3)).toContain("Weekly");
    expect(rows.at(-2)).toContain("new ws: █");
    expect(rows).toHaveLength(20);
    expect(footerRows(IDLE_FOOTER, 20)).toEqual([]);
    expect(bodyRowsFor(20, 0, footerRows(EMPTY_PROMPT, 60).length)).toBe(bodyRowsFor(20) - 1);
  });

  test("printable keys type, including sidebar keys; backspace deletes one character", () => {
    expect(type("q j 9").text).toBe("q j 9");
    const step = promptInput({ text: "ab" }, key("\x7f"));
    expect(step).toEqual({ kind: PromptStepKind.Edit, prompt: { text: "a" } });
    expect(promptInput({ text: "" }, key("\b"))).toEqual({ kind: PromptStepKind.Edit, prompt: { text: "" } });
  });

  test("Esc and Ctrl-C cancel, Enter submits, arrows and clicks do nothing", () => {
    const p = { text: "overbridge 79" };
    expect(promptInput(p, key("escape"))).toEqual({ kind: PromptStepKind.Cancel });
    expect(promptInput(p, key("ctrl-c"))).toEqual({ kind: PromptStepKind.Cancel });
    expect(promptInput(p, key("enter"))).toEqual({ kind: PromptStepKind.Submit, prompt: p });
    expect(promptInput(p, key("up"))).toEqual({ kind: PromptStepKind.Edit, prompt: p });
    expect(promptInput(p, { kind: "click", col: 0, row: 0 })).toEqual({ kind: PromptStepKind.Edit, prompt: p });
  });

  test("the footer shows the prompt, keeping the end of long text visible", () => {
    expect(strip(footerRow(EMPTY_PROMPT, 20)).trimEnd()).toBe("new ws: █");
    const long: Footer = { kind: FooterKind.Prompt, prompt: { text: "web-monorepo ENG-12345" } };
    expect(strip(footerRow(long, 16))).toBe("…repo ENG-12345█");
    expect(strip(footerRow({ kind: FooterKind.Prompt, prompt: { text: "", id: "79" } }, 30)).trimEnd()).toBe("repo for 79: █");
  });

  test("a key binding's prompt asks its own question, and its outcome is a dim note", () => {
    expect(strip(footerRow({ kind: FooterKind.Prompt, prompt: { text: "after NNI", binding: "N", label: "Note" } }, 30)).trimEnd()).toBe("Note: after NNI█");
    expect(strip(footerRow({ kind: FooterKind.Busy, id: "note", verb: BusyVerb.Running }, 30)).trimEnd()).toBe("running note…");
    const note = footerRow({ kind: FooterKind.Note, message: "note: done" }, 30);
    expect(note).not.toContain("\x1b[31m");
    expect(strip(note).trimEnd()).toBe("note: done");
  });

  test("busy and error footers", () => {
    expect(strip(footerRow({ kind: FooterKind.Busy, id: "79" }, 20)).trimEnd()).toBe("starting 79…");
    const err = footerRow({ kind: FooterKind.Error, message: "79: not found in github" }, 30);
    expect(err).toContain("\x1b[31m");
    expect(strip(err).trimEnd()).toBe("79: not found in github");
  });

  test("<repo> <id> runs as typed", () => {
    expect(parseStart({ text: " web-monorepo  ENG-123 " }, ["overbridge"])).toEqual({ kind: StartPlanKind.Run, repo: "web-monorepo", id: "ENG-123" });
  });

  test("an id alone uses the one repo the workspace holds", () => {
    expect(parseStart({ text: "79" }, ["overbridge"])).toEqual({ kind: StartPlanKind.Run, repo: "overbridge", id: "79" });
  });

  test("an id alone asks for the repo when the workspace holds none or several, then runs with the answer", () => {
    expect(parseStart({ text: "79" }, [])).toEqual({ kind: StartPlanKind.AskRepo, id: "79" });
    expect(parseStart({ text: "79" }, ["a", "b"])).toEqual({ kind: StartPlanKind.AskRepo, id: "79" });
    expect(parseStart({ text: "overbridge", id: "79" }, ["a", "b"])).toEqual({ kind: StartPlanKind.Run, repo: "overbridge", id: "79" });
  });

  test("empty or extra words are invalid, with an example", () => {
    expect(parseStart({ text: "  " }, ["overbridge"])).toEqual({ kind: StartPlanKind.Invalid, message: "type <repo> <id> or <id>, such as overbridge 123" });
    expect(parseStart({ text: "a b c" }, []).kind).toBe(StartPlanKind.Invalid);
    expect(parseStart({ text: "", id: "79" }, []).kind).toBe(StartPlanKind.Invalid);
    expect(parseStart({ text: "a b", id: "79" }, []).kind).toBe(StartPlanKind.Invalid);
  });
});

describe("killStep", () => {
  test("the first press arms the kill and says how to confirm it", () => {
    expect(killStep("w1", undefined, 1_000)).toEqual({ kind: KillStepKind.Arm, armedAtMs: 1_000, message: `press ${KILL_KEY} again within 5s to kill w1; unsaved work is lost` });
  });

  test("a second press within 5s kills", () => {
    expect(killStep("w1", 1_000, 6_000)).toEqual({ kind: KillStepKind.Kill });
  });

  test("a second press after 5s arms again", () => {
    expect(killStep("w1", 1_000, 6_001)).toMatchObject({ kind: KillStepKind.Arm, armedAtMs: 6_001 });
  });

  test("an orchestration tab is refused, armed or not", () => {
    expect(killStep("@root", 1_000, 1_500)).toEqual({ kind: KillStepKind.Refuse, message: "@root is an orchestration tab; only a workspace can be killed" });
  });
});

const daemonSays = (status: number, body: string) => ({ call: async () => ({ status, body }), nowMs: () => 0, key: () => "k", cwd: () => "/ws", env: () => undefined });

describe("a lifecycle key goes through the daemon first", () => {
  test("an answering daemon runs it and no child is spawned", async () => {
    const calls: string[][] = [];
    const spawn = async (cmd: string[]) => (calls.push(cmd), { code: 0, stderr: "" });
    expect(await runFreeze("w1", spawn, daemonSays(200, '{"id":"a","status":"ok"}'))).toEqual(IDLE_FOOTER);
    expect(await runStart("app", "7", spawn, daemonSays(200, '{"id":"b","status":"ok"}'))).toEqual(IDLE_FOOTER);
    expect(calls).toEqual([]);
  });

  test("a refusal is shown and never rerun as a child", async () => {
    const calls: string[][] = [];
    const spawn = async (cmd: string[]) => (calls.push(cmd), { code: 0, stderr: "" });
    expect(await runFreeze("w1", spawn, daemonSays(400, '{"error":"w1 has unsaved work"}'))).toEqual({ kind: FooterKind.Error, message: "w1 has unsaved work" });
    expect(calls).toEqual([]);
  });
});

describe("runFreeze", () => {
  test("runs overbridge icebox on the workspace and returns to idle on success", async () => {
    const calls: string[][] = [];
    expect(await runFreeze("w1", async (cmd) => (calls.push(cmd), { code: 0, stderr: "" }))).toEqual(IDLE_FOOTER);
    expect(calls[0]!.slice(-2)).toEqual(["icebox", "w1"]);
  });

  test("a refusal shows icebox's reason without the CLI prefix", async () => {
    const stderr = "overbridge: w1 has uncommitted changes or unpushed commits in app; commit and push first\n";
    expect(await runFreeze("w1", async () => ({ code: 1, stderr }))).toEqual({ kind: FooterKind.Error, message: "w1 has uncommitted changes or unpushed commits in app; commit and push first" });
  });

  test("a spawn that throws becomes an error footer", async () => {
    const footer = await runFreeze("w1", async () => {
      throw new Error("ENOENT");
    });

    expect(footer).toEqual({ kind: FooterKind.Error, message: "could not run overbridge icebox: ENOENT" });
  });

  test("the busy footer says what runs", () => {
    expect(footerRow({ kind: FooterKind.Busy, id: "w1", verb: BusyVerb.Freezing }, 20).replace(/[[0-9;]*m/g, "").trimEnd()).toBe("freezing w1…");
  });
});

describe("runStart", () => {
  const spawner = (result: Finished) => {
    const calls: string[][] = [];

    return { calls, spawn: async (cmd: string[]) => (calls.push(cmd), result) };
  };

  test("runs overbridge start with the repo and id, and returns to idle on success", async () => {
    const s = spawner({ code: 0, stderr: "ENG-1 already exists; switching to it\n" });
    expect(await runStart("web-monorepo", "ENG-1", s.spawn)).toEqual(IDLE_FOOTER);
    expect(s.calls[0]!.slice(-3)).toEqual(["start", "web-monorepo", "ENG-1"]);
  });

  test("a failed start shows the last stderr line without the CLI prefix", async () => {
    const s = spawner({ code: 1, stderr: "fetching\noverbridge: 79: not found in github\n\n" });
    expect(await runStart("overbridge", "79", s.spawn)).toEqual({ kind: FooterKind.Error, message: "79: not found in github" });
  });

  test("a failure with no stderr names the command and exit code", async () => {
    expect(await runStart("x", "1", spawner({ code: 2, stderr: "" }).spawn)).toEqual({ kind: FooterKind.Error, message: "overbridge start x 1 failed with exit code 2" });
  });

  test("a spawn that throws becomes an error footer, not a crash", async () => {
    const footer = await runStart("x", "1", async () => {
      throw new Error("ENOENT");
    });

    expect(footer).toEqual({ kind: FooterKind.Error, message: "could not run overbridge start: ENOENT" });
  });
});

describe("busy motion", () => {
  const busy: Entry = { ...entry("b", GLYPHS.busy), state: "busy" };
  const idle: Entry = { ...entry("i", GLYPHS.idle), state: "idle" };

  test("busy frame is a pure function of the clock and as wide as the static glyph", () => {
    expect(busyFrame(0)).toBe(BUSY_FRAMES[0]!);
    expect(busyFrame(FRAME_MS)).toBe(BUSY_FRAMES[1]!);
    expect(busyFrame(FRAME_MS * BUSY_FRAMES.length)).toBe(BUSY_FRAMES[0]!);

    for (const f of BUSY_FRAMES) expect(textWidth(f)).toBe(textWidth(GLYPHS.busy));
  });

  test("while-active animates only busy cards", () => {
    const [b, i] = animate([busy, idle], FRAME_MS, Motion.WhileActive);
    expect(b!.glyph).toBe(BUSY_FRAMES[1]!);
    expect(i).toBe(idle);
  });

  test("a faulted busy card and one with another glyph keep theirs", () => {
    const faulted: Entry = { ...busy, fault: "bad cache" };
    const custom: Entry = { ...busy, glyph: "★" };
    const out = animate([faulted, custom], FRAME_MS, Motion.WhileActive);
    expect(out[0]).toBe(faulted);
    expect(out[1]).toBe(custom);
  });

  test("off, and a list with nothing busy, come back untouched", () => {
    const l = [busy, idle];
    expect(animate(l, FRAME_MS, Motion.Off)).toBe(l);
    const quiet = [idle];
    expect(animate(quiet, FRAME_MS, Motion.WhileActive)).toBe(quiet);
  });

  test("sidebar motion defaults, reads repos.toml and rejects nonsense", () => {
    expect(sidebarMotion()).toBe(Motion.WhileActive);
    writeFileSync(reposFile(), '[sidebar]\nmotion = "off"\n');
    expect(sidebarMotion()).toBe(Motion.Off);
    writeFileSync(reposFile(), '[sidebar]\nmotion = "always"\n');
    expect(() => sidebarMotion()).toThrow("sidebar.motion must be one of");
  });
});

describe("recently finished", () => {
  const plain = (r: string) => r.replace(/\x1b\[[0-9;]*m/g, "");
  const HOUR_MS = 3_600_000;

  const finished = (ws: string, stage?: Stage, cause: CleanupCause = CleanupCause.Cleanup): CleanupRecord => {
    const r: CleanupRecord = { ws, label: `${ws} label`, atMs: 0, outcome: CleanupOutcome.Removed, cause };

    return stage === undefined ? r : { ...r, stage };
  };

  const records = [finished("gone1", Stage.Ci), finished("gone2", Stage.Implement, CleanupCause.Kill), finished("gone3", undefined, CleanupCause.Merged)];

  test("lists each removed workspace under its header, with how far it got, in rows the cards leave empty", () => {
    const short = list.slice(0, 2);
    const rows = renderSidebar(short, 0, { offset: 0, height: 20, width: 40, limits: undefined, now: 2 * HOUR_MS, version: "", footer: IDLE_FOOTER, view: {}, help: [], finished: records }).map(plain);
    expect(rows).toHaveLength(20);

    for (const r of rows) expect(textWidth(r)).toBe(40);
    const header = rows.findIndex((r) => r.includes("Recently finished"));
    expect(header).toBeGreaterThan(rows.findIndex((r) => r.includes("⌥2 ")));
    expect(rows[header + 1]).toContain("gone1 label");
    expect(rows[header + 1]).toContain("PR open · CI · 2h");
    expect(rows[header + 2]).toContain("abandoned · implement");
    expect(rows[header + 3]).toContain("merged");
  });

  test("a full list leaves no room, so the section does not show", () => {
    const rows = renderSidebar(list, 0, { offset: 0, height: 12, width: 40, limits: undefined, now: 0, version: "", footer: IDLE_FOOTER, view: {}, help: [], finished: records }).map(plain);
    expect(rows.some((r) => r.includes("Recently finished"))).toBe(false);
  });

  test.each([
    [0, 0],
    [1, 0],
    [2, 2],
    [records.length + 1, records.length + 1],
    [records.length + 5, records.length + 1],
  ])("with %i spare rows it draws %i", (spare, drawn) => {
    const rows = finishedRows(records, 40, 0, spare).map(plain);
    expect(rows).toHaveLength(drawn);

    if (drawn > 0) {
      expect(rows[0]).toContain("Recently finished");
    }
  });

  test("a narrow row keeps part of the workspace name", () => {
    expect(plain(finishedRow({ ...finished("removed-workspace-name", Stage.Implement), label: "removed-workspace-name" }, 24, 2 * HOUR_MS))).toStartWith("removed-w");
  });

  test.each([
    [finished("a", Stage.Ci), "PR open · CI"],
    [finished("a", Stage.Implement, CleanupCause.Kill), "abandoned · implement"],
    [finished("a", undefined, CleanupCause.Merged), "merged"],
    [{ ...finished("a", Stage.Check), pr: PrFate.Open }, "PR open · local check"],
    [{ ...finished("a", Stage.Ci), pr: PrFate.Merged }, "merged"],
    [finished("a", undefined, CleanupCause.SessionEnded), `removed · ${CleanupCause.SessionEnded}`],
  ])("%o reads %s", (r, text) => {
    expect(finishedText(r)).toBe(text);
  });

  test("no cleanups, no section", () => {
    const rows = renderSidebar(list.slice(0, 1), 0, { offset: 0, height: 20, width: 40, limits: undefined, now: 0 }).map(plain);
    expect(rows.some((r) => r.includes("Recently finished"))).toBe(false);
  });
});
