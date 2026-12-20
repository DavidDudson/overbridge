import { withCard } from "./helpers/state-card";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { JsonValue } from "../src/json";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sidebarLayout } from "../src/config";
import { reposFile } from "../src/paths";
import { type Entry, EMPTY_PROMPT, prsOf, stacksOf, workspaceOrder, entryHeight, entryHeights, entryLines, FooterKind, renderSidebar, Section } from "../src/sidebar";
import { COMPACT_BELOW, type CardView, detailRows, isCompact, promptWithHint, toggledLayout, viewFor } from "../src/sidebar-card";
import { layoutChoiceFile, layoutOf, readLayoutChoice, toggleLayoutChoice } from "../src/sidebar-layout-choice";
import { barText, Stage } from "../src/progress";
import { progressStub } from "./helpers/progress";
import { parseToolCalls, recentToolCalls } from "../src/history-tail";
import type { Limits } from "../src/limits";
import { inverse, textWidth } from "../src/term";
import { cardId, cardLabel } from "../src/top";

const plain = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");
const entry = (tab: string, over: Partial<Entry> = {}): Entry => withCard({ tab, section: Section.Workspaces, glyph: "󰓦", label: tab, ...over });
const stacked = entry("a", { label: "12 Add dark mode to the settings page", state: "busy", stacks: [{ prs: [1, 2, 3], current: 2 }], prs: [{ number: 2, status: "failing" }] });

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-card-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("layout", () => {
  test("auto is compact below the threshold; compact and wide force", () => {
    expect(isCompact("auto", COMPACT_BELOW - 1)).toBe(true);
    expect(isCompact("auto", COMPACT_BELOW)).toBe(false);
    expect(isCompact("compact", 200)).toBe(true);
    expect(isCompact("wide", 12)).toBe(false);
  });

  test("[sidebar] layout reads repos.toml: auto by default, rejects unknown values", () => {
    expect(sidebarLayout()).toBe("auto");
    writeFileSync(reposFile(), '[sidebar]\nlayout = "compact"\n');
    expect(sidebarLayout()).toBe("compact");
    writeFileSync(reposFile(), '[sidebar]\nlayout = "tiny"\n');
    expect(() => sidebarLayout()).toThrow("sidebar.layout");
  });

  const withBar = { ...stacked, itemId: "#12", progress: progressStub(Stage.Plan, [], "plan") };

  test("a compact card is one row: the item id and the progress bar, no title, status or stack lines", () => {
    const row = entryLines(withBar, 0, false, 40, { compact: true });
    expect(row).toHaveLength(1);
    expect(plain(row[0]!)).toContain("#12 ");
    expect(plain(row[0]!)).toContain(barText(withBar.progress.bar));
    expect(plain(row[0]!)).not.toContain("dark mode");
    expect(textWidth(plain(row[0]!))).toBe(40);
    expect(entryHeight(withBar, 0, 40, { compact: true })).toBe(1);
  });

  test("a compact card drops the bar when it does not fit, and falls back to the label with no item id", () => {
    expect(plain(entryLines(withBar, 0, false, 12, { compact: true })[0]!).trim()).toBe(`⌥1 ${withBar.glyph} #12`);
    expect(plain(entryLines(entry("task-x"), 0, false, 30, { compact: true })[0]!)).toContain("task-x");
  });

  test("the selected compact card is one highlighted row that keeps the id and bar", () => {
    const row = entryLines(withBar, 0, true, 40, { compact: true });
    expect(row).toEqual([inverse(plain(row[0]!))]);
    expect(plain(row[0]!)).toContain(`#12 ${barText(withBar.progress.bar)}`);
    expect(textWidth(plain(row[0]!))).toBe(40);
  });

  test.each([[{ headline: "12 Add x" }, "#12"], [{ headline: "ENG-123 Add x" }, "ENG-123"], [{}, undefined], [{ headline: "" }, undefined]] as const)("cardId of %o is %p", (cache, id) => {
    expect(cardId(cache)).toBe(id);
  });

  test("cardLabel leads with the card id", () => {
    expect(cardLabel("ws", { headline: "12 x", title: "Add x" })).toStartWith("#12: ");
  });

  test.each([{ fault: "x" }, { error: "x" }, { blocked: "merged-unsaved" }, { unsaved: true }] as const)("a compact card with a problem is still one row: %o", (over) => {
    const e = entry("b", over);
    expect(entryLines(e, 0, false, 30, { compact: true })).toHaveLength(1);
    expect(entryHeight(e, 0, 30, { compact: true })).toBe(1);
  });

  test("orchestration cards stay whole when compact", () => {
    const root = entry("@root", { section: Section.Orchestration, state: "busy" });
    expect(entryHeight(root, 0, 30, { compact: true })).toBe(entryHeight(root, 0, 30));
    expect(entryLines(root, 0, false, 30, { compact: true })).toHaveLength(entryHeight(root, 0, 30, { compact: true }));
  });

  test("the view key flips whatever draws now", () => {
    expect(toggledLayout("auto", COMPACT_BELOW - 1)).toBe("wide");
    expect(toggledLayout("auto", COMPACT_BELOW)).toBe("compact");
    expect(toggledLayout("compact", 200)).toBe("wide");
    expect(toggledLayout("wide", 12)).toBe("compact");
  });

  test("the saved choice wins over the setting; none falls back to it", () => {
    expect(layoutOf("wide", "compact")).toBe("wide");
    expect(layoutOf(undefined, "compact")).toBe("compact");
  });

  test("toggling is shared through a file, which goes away once the setting draws the same", () => {
    expect(readLayoutChoice()).toBeUndefined();
    toggleLayoutChoice("auto", 60);
    expect(readLayoutChoice()).toBe("compact");
    toggleLayoutChoice("auto", 60);
    expect(readLayoutChoice()).toBeUndefined();
    expect(existsSync(layoutChoiceFile())).toBe(false);
    toggleLayoutChoice("compact", 60);
    expect(readLayoutChoice()).toBe("wide");
  });

  test("a choice file holding anything else is ignored", () => {
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
    writeFileSync(layoutChoiceFile(), '"tiny"');
    expect(readLayoutChoice()).toBeUndefined();
  });
});

describe("expanded card", () => {
  const view: CardView = { expanded: { tab: "a", now: 100_000, toolCalls: [{ label: "Bash:test", at: 97_000 }, { label: "Edit", at: 60_000 }] } };

  test("shows the full title, PR number, CI state and last tool calls", () => {
    const text = plain(entryLines(stacked, 0, false, 30, view).join("\n"));
    expect(text).toContain("12 Add dark mode");
    expect(text).toContain("settings page");
    expect(text).toContain("PR #2 · failing");
    expect(text).toContain("CI failing");
    expect(text).toContain("Bash:test 3s");
    expect(text).toContain("Edit 40s");
  });

  test("never clips a long title", () => {
    const long = entry("a", { label: Array.from({ length: 14 }, (_, i) => `word${String(i + 1).padStart(2, "0")}`).join(" ") });
    const text = plain(entryLines(long, 0, false, 24, { expanded: { tab: "a", toolCalls: [], now: 0 } }).join(" "));
    expect(text).toContain("word14");
  });

  test("its height matches its lines and only the named tab expands", () => {
    expect(entryHeight(stacked, 0, 30, view)).toBe(entryLines(stacked, 0, true, 30, view).length);
    expect(entryHeights([stacked, entry("b")], 34, view)[1]).toBe(3); // two rows and the header of its lane
  });

  test("a card with no PR or calls says so", () => {
    const text = plain(entryLines(entry("a"), 0, false, 30, { expanded: { tab: "a", toolCalls: [], now: 0 } }).join("\n"));
    expect(text).toContain("no PR yet");
    expect(text).toContain("no tool calls yet");
  });
});

describe("prompt hints", () => {
  test("the prompt row gets a key hint only when it fits", () => {
    expect(plain(promptWithHint("new ws: █", 40)!)).toContain("esc cancel");
    expect(textWidth(plain(promptWithHint("new ws: █", 40)!))).toBe(40);
    expect(promptWithHint("new ws: █", 20)).toBeUndefined();
  });
});

describe("expanded card PR and CI rows", () => {
  const rows = (prs: Entry["prs"]) => detailRows(entry("a", { prs }), [], 0);
  test.each([["failing", "CI failing"], ["pending", "CI pending"], ["mergeable", "CI passing"], ["merged", "CI passing"]] as const)("%s shows %s", (status, ci) => {
    expect(rows([{ number: 1, status }])).toContain(ci);
  });
  test("a draft, conflict or unknown PR has no CI row", () => {
    for (const status of ["blocked", "conflict", "unknown", "closed"] as const) expect(rows([{ number: 1, status }]).some((r) => r.startsWith("CI"))).toBe(false);
  });
  test("a stack shows every PR and the worst CI state", () => {
    const r = rows([{ number: 1, status: "mergeable" }, { number: 2, status: "failing" }, { number: 3, status: "pending" }]);
    expect(r.filter((x) => x.startsWith("PR #"))).toHaveLength(3);
    expect(r).toContain("CI failing");
  });
  test("unreadable tool calls are said so", () => {
    expect(detailRows(entry("a"), undefined, 0)).toContain("tool calls unreadable");
  });
});

describe("workspaceOrder", () => {
  test("lists the main workspaces in tab order, then reviews, and leaves out iceboxed ones", () => {
    const record = (extra: { iceboxed?: { at: string }; review?: { slug: string; pr: number; status: string } }) => ({ repos: {}, ...extra });
    // SAFETY: the fixture records carry only the fields workspaceOrder reads.
    const state = { version: 1, workspaces: { b: record({}), a: record({}), c: record({ iceboxed: { at: "x" } }), r: record({ review: { slug: "s", pr: 1, status: "ready" } }) } } as never;

    expect(workspaceOrder(["b"], state)).toEqual([{ ws: "b", section: "workspaces" }, { ws: "a", section: "workspaces" }, { ws: "r", section: "reviews" }]);
  });
});

describe("stacksOf", () => {
  test("lists each claimed stack with the group every layer has reached", () => {
    const pr = (number: number, status: string, draft = false) => ({ number, repo: "r", stack: [1, 2], claimed: true, draft, behind: false, status });
    // SAFETY: the fixture links carry only the fields stacksOf reads.
    const links = [{ pr: pr(1, "mergeable"), status: "mergeable" }, { pr: pr(2, "pending"), status: "pending" }] as never;

    expect(stacksOf({ links })).toEqual([
      { prs: [1, 2], current: 1, reached: { 1: "●", 2: "◑" } },
      { prs: [1, 2], current: 2, reached: { 1: "●", 2: "◑" } },
    ]);
  });
});

describe("prsOf", () => {
  const pr = (over: { claimed?: boolean }) => ({ label: "p", url: "u", pr: { number: 5, stack: [5], ...over } });
  test("keeps claimed PRs with their status, skips unclaimed ones and links with no PR", () => {
    // SAFETY: the fixture links carry only the fields prsOf reads.
    const links = [pr({ claimed: false }), { label: "item", url: "u" }, { ...pr({}), status: "mergeable" }, pr({ claimed: true })] as never;
    expect(prsOf({ links })).toEqual([{ number: 5, status: "mergeable" }, { number: 5, status: "unknown" }]);
  });
});

describe("viewFor", () => {
  test("reads tool calls only for the expanded tab, and reports a failed read", () => {
    const seen: string[] = [];
    const read = (t: string) => (seen.push(t), [{ label: "Edit", at: 1 }]);
    expect(viewFor("auto", 60, undefined, read)).toEqual({ compact: false });
    expect(seen).toEqual([]);
    expect(viewFor("auto", 30, "a", read, 5)).toEqual({ compact: true, expanded: { tab: "a", toolCalls: [{ label: "Edit", at: 1 }], now: 5 } });
    expect(seen).toEqual(["a"]);
    expect(viewFor("wide", 30, "a", () => { throw new Error("EACCES"); }, 5).expanded?.toolCalls).toBeUndefined();
  });
});

describe("recent tool calls", () => {
  const line = (r: Record<string, JsonValue>) => JSON.stringify({ kind: "claude", ...r });
  const text = [line({ at: 1, event: "PreToolUse", tool: "Read" }), line({ at: 2, event: "PostToolUse", tool: "Read" }), line({ at: 3, event: "PreToolUse", tool: "Bash", cls: "test" }), "{cut", line({ at: 4, event: "PreToolUse", tool: "Edit" }), line({ at: 5, event: "Stop" })].join("\n");

  test("takes the newest PreToolUse records, newest first, skipping bad lines", () => {
    expect(parseToolCalls(text, 3).map((c) => c.label)).toEqual(["Edit", "Bash:test", "Read"]);
    expect(parseToolCalls(text, 1)).toHaveLength(1);
  });

  test("control characters in a tool name never reach the terminal", () => {
    expect(parseToolCalls(line({ at: 1, event: "PreToolUse", tool: "mcp\x1b]0;x\x07__t" }), 1)[0]!.label).toBe("mcp]0;x__t");
  });

  test("a missing file is no calls; another read failure throws", () => {
    expect(recentToolCalls("z", 3, join(tmp, "nope"))).toEqual([]);
    expect(() => recentToolCalls("z", 3, tmp)).toThrow();
  });

  test("reads the file tail and caches until the file changes", () => {
    const file = join(tmp, "h.jsonl");
    writeFileSync(file, text + "\n");
    const first = recentToolCalls("x", 3, file);
    expect(recentToolCalls("x", 3, file)).toBe(first);
    appendFileSync(file, line({ at: 9, event: "PreToolUse", tool: "Grep" }) + "\n");
    expect(recentToolCalls("x", 3, file)[0]!.label).toBe("Grep");
    expect(recentToolCalls("x", 3, join(tmp, "missing"))).toEqual([]);
  });

  test("a long history is read from its end only", () => {
    const file = join(tmp, "big.jsonl");
    mkdirSync(tmp, { recursive: true });
    writeFileSync(file, line({ at: 1, event: "PreToolUse", tool: "Old" }) + "\n" + (line({ at: 2, event: "Stop" }) + "\n").repeat(2000) + line({ at: 3, event: "PreToolUse", tool: "New" }) + "\n");
    expect(recentToolCalls("y", 3, file).map((c) => c.label)).toEqual(["New"]);
  });
});

describe("no row spills past the pane", () => {
  const list: Entry[] = [
    entry("@root", { section: Section.Orchestration, glyph: "🧭", label: "Root" }),
    stacked,
    entry("b", { glyph: "󰋗", state: "waiting", label: "日本語のとても長いタイトルが入ります and more words", error: "the pre-remove hook failed with a long message" }),
    entry("c", { label: "supercalifragilisticexpialidocious-unbroken-word", state: "done", blocked: "merged-unsaved", prs: [{ number: 7, status: "mergeable" }] }),
    entry("d", { fault: "bad cache", label: "d" }),
  ];

  const limits: Limits = { at: 1, fiveHour: { pct: 91, resetsAt: 9e9 }, weekly: { pct: 40, resetsAt: 9e9 } };

  const footers = [
    undefined,
    EMPTY_PROMPT,
    { kind: FooterKind.Prompt, prompt: { text: "some long typed text that overflows the row", id: "123" } } as const,
    { kind: FooterKind.Busy, id: "a-long-id-1234567890" } as const,
    { kind: FooterKind.Error, message: "start failed: something went quite wrong here" } as const,
  ];

  for (const compact of [false, true]) {
    for (let width = 24; width <= 40; width++) {
      test(`${compact ? "compact" : "wide"} at ${width} columns`, () => {
        for (const current of [0, 1, 2, 3]) {
          for (const expanded of [false, true]) {
            const view: CardView = { compact };

            if (expanded) view.expanded = { tab: list[current]!.tab, now: 10_000, toolCalls: [{ label: "Bash:typecheck", at: 1000 }, { label: "mcp__server__a_long_tool_name", at: 2000 }] };

            for (const footer of footers) {
              const rows = renderSidebar(list, current, { offset: 0, height: 30, width, limits, now: 5e8, version: "v1.2.3-a-long-version", footer, view });
              expect(rows).toHaveLength(30);

              for (const r of rows) expect(textWidth(plain(r))).toBe(width);
            }
          }
        }
      });
    }
  }
});
