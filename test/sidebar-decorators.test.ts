import { withCard } from "./helpers/state-card";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type DecorInput, type DecorRecord, MIN_BADGE_COLS } from "../src/decorators";
import { helpGroups } from "../src/help-keys";
import type { DecoratorSpec } from "../src/project-config";
import {
  arrangeEntries,
  badgedPlain,
  badgedRow,
  decorateReader,
  decorInput,
  EMPTY_MODEL,
  type Entry,
  entryLines,
  gather,
  GROUP_KEY,
  renderSidebar,
  Section,
  type SidebarReaders,
  startsLane,
  withDecor,
  workspacesTitle,
} from "../src/sidebar";
import type { State } from "../src/state";
import { textWidth } from "../src/term";

const plain = (rows: string[]) => rows.map((r) => r.replace(/\x1b\[[0-9;]*m/g, "").trimEnd());
const spec = (id: string, extra: Partial<DecoratorSpec> = {}): DecoratorSpec => ({ id, run: "x", timeoutSeconds: 10, refreshSeconds: 60, ...extra });
const card = (tab: string, extra: Partial<Entry> = {}): Entry => withCard({ tab, section: Section.Workspaces, glyph: "○", label: tab, ...extra });
const orch = (tab: string): Entry => ({ tab, section: Section.Orchestration, glyph: "", label: tab });

const state: State = {
  version: 1,
  workspaces: {
    "ENG-1": { created: "now", repos: { web: { branch: "feat/ENG-1-a", pr: 12 }, api: { branch: "feat/ENG-1-b" } } },
    "ENG-2": { created: "now", repos: {} },
  },
};

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-sidebar-decor-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

const okReaders = (list: Entry[]): SidebarReaders => ({
  tabOrder: () => list.map((e) => e.tab),
  keepOrchestration: () => {},
  sweep: () => {},
  readState: () => ({ state }),
  queue: () => ({ running: [], waiting: [] }),
  entries: () => list,
  reap: () => ({ unsaved: new Set(), faults: new Map() }),
  limits: () => undefined,
});

describe("with no decorators configured, nothing changes", () => {
  test("the reader reads nothing, starts nothing, and the poll and the frame are the same as without one", () => {
    const list = [orch("@root"), card("ENG-1", { state: "busy" }), card("ENG-2")];
    let ticks = 0;

    const reader = decorateReader(
      () => [],
      () => {
        ticks += 1;

        return new Map();
      },
    );

    expect(reader(list, state)).toBeUndefined();
    const without = gather(okReaders(list), EMPTY_MODEL);
    const withReader = gather({ ...okReaders(list), decorate: reader }, EMPTY_MODEL);
    expect(withReader).toEqual(without);
    expect(ticks).toBe(0);
    const frame = (m: typeof without) => renderSidebar(arrangeEntries(m.list, "alpha", false).list, 1, { offset: 0, height: 30, width: 40, limits: undefined, now: 0 });
    expect(frame(withReader)).toEqual(frame(without));
  });
});

describe("decorInput", () => {
  test("the workspace cards only, by name, with their claims; orchestration tabs, review environments and admin workspaces are left out", () => {
    const list = [orch("@root"), card("ENG-2"), card("ENG-1", { itemId: "ENG-1", label: "ENG-1: one", state: "busy" }), card("review-x", { section: Section.Reviews }), card("admin", { admin: true })];
    const given: DecorInput = decorInput(list, state);
    expect(given).toEqual({
      workspaces: [
        { name: "ENG-1", item: "ENG-1", title: "ENG-1: one", agent: "busy", lane: "working", repos: [{ repo: "api", branch: "feat/ENG-1-b" }, { repo: "web", branch: "feat/ENG-1-a", pr: 12 }] },
        { name: "ENG-2", title: "ENG-2", lane: "stopped", repos: [] },
      ],
    });
  });
});

describe("decorated cards", () => {
  const specs = [spec("oli", { groups: ["MINE", "REVIEWING", "SIDE"] })];

  const records = new Map<string, DecorRecord | undefined>([
    ["oli", { key: "k", at: 1, rows: { "ENG-1": { badges: [{ text: "✎ waits on #4321", color: "yellow" }], sort: 2, group: "MINE" }, "ENG-2": { sort: 1, group: "SIDE" }, "ENG-3": { sort: 0 } } }],
  ]);

  // all at rest, so all in the Stopped lane: a sort orders the cards within each lane, as the built-in modes do
  const list = withDecor([orch("@root"), card("ENG-1", { state: "idle" }), card("ENG-2", { state: "idle" }), card("ENG-3", { state: "idle" })], specs, records);

  test("the reader runs the tick on the cards' input and gives the footer the first error", () => {
    const seen: DecorInput[] = [];

    const reader = decorateReader(
      () => specs,
      (_s, given) => {
        seen.push(given);

        return new Map([["oli", { key: "k", at: 1, rows: {}, error: "timed out after 10s" }]]);
      },
    );

    const out = reader([card("ENG-1")], state);
    expect(seen.map((g) => g.workspaces.map((w) => w.name))).toEqual([["ENG-1"]]);
    expect(out?.error).toBe("decorator oli: timed out after 10s");
    const model = gather({ ...okReaders([card("ENG-1")]), decorate: reader }, EMPTY_MODEL);
    expect(model.decorError).toBe("decorator oli: timed out after 10s");
  });

  test("a card's badges follow its status text, in their own colour", () => {
    const [, sub] = entryLines(list[1]!, 0, false, 50);
    expect(plain([sub!])[0]).toContain("idle ✎ waits on #4321");
    expect(sub).toContain("\x1b[33m✎ waits on #4321");
  });

  test("a short row cuts the badges first, then the text, and keeps the edge at the right", () => {
    const wide = badgedRow("     finished", [{ text: "✎ waits on #4321" }, { text: "▲ high" }], undefined, 40);
    expect(badgedPlain(wide)).toBe(`     finished ✎ waits on #4321 ▲ high${" ".repeat(3)}`);
    const narrow = badgedRow("     finished · stage text", [{ text: "✎ waits on #4321" }], undefined, 30);
    expect(textWidth(badgedPlain(narrow))).toBe(30);
    // the badge goes down to six columns before the text is cut at all
    expect(badgedPlain(narrow)).toBe("     finished · stage … ✎ wai…");
    const tiny = badgedRow("     a long status text that fills", [{ text: "✎ waits on #4321" }], "◔", 30);
    expect(textWidth(badgedPlain(tiny))).toBe(30);
    expect(textWidth(tiny.badges[0]!.text)).toBe(MIN_BADGE_COLS);
    expect(badgedPlain(tiny)).toEndWith(" ◔");
  });

  test("a decorator's sort orders the cards within their lane, lowest first", () => {
    expect(arrangeEntries(list, "decor:oli", false).list.map((e) => e.tab)).toEqual(["@root", "ENG-3", "ENG-2", "ENG-1"]);
  });

  test("a group view heads the cards with the decorator's groups, in its config order, other last", () => {
    const grouped = arrangeEntries(list, "alpha", false, undefined, { id: "oli", listed: specs[0]!.groups! }).list;
    expect(grouped.map((e) => [e.tab, e.group])).toEqual([
      ["@root", undefined],
      ["ENG-1", "MINE"],
      ["ENG-2", "SIDE"],
      ["ENG-3", "other"],
    ]);
    expect(grouped.map((_, i) => startsLane(grouped, i))).toEqual([false, true, true, true]);
    const rows = plain(renderSidebar(grouped, 1, { offset: 0, height: 30, width: 40, limits: undefined, now: 0 }));
    expect(rows.some((r) => r.includes("── ▸ MINE"))).toBe(true);
    expect(rows.some((r) => r.includes("── ▸ SIDE"))).toBe(true);
    expect(rows.some((r) => r.includes("── ▸ Other"))).toBe(true);
    expect(rows.some((r) => r.includes("Stopped"))).toBe(false);
  });

  test("a group view with several cards per group keeps each group's cards together, in the sort, under one heading each", () => {
    const many = new Map<string, DecorRecord | undefined>([
      ["oli", { key: "k", at: 1, rows: { "ENG-1": { group: "SIDE", sort: 2 }, "ENG-2": { group: "MINE", sort: 9 }, "ENG-3": { group: "SIDE", sort: 1 }, "ENG-4": { group: "MINE", sort: 3 } } }],
    ]);

    const cards = withDecor([orch("@root"), ...["ENG-1", "ENG-2", "ENG-3", "ENG-4"].map((n) => card(n, { state: "idle" }))], specs, many);
    const grouped = arrangeEntries(cards, "decor:oli", false, undefined, { id: "oli", listed: specs[0]!.groups! }).list;
    expect(grouped.map((e) => [e.tab, e.group])).toEqual([
      ["@root", undefined],
      ["ENG-4", "MINE"],
      ["ENG-2", "MINE"],
      ["ENG-3", "SIDE"],
      ["ENG-1", "SIDE"],
    ]);
    expect(grouped.map((_, i) => startsLane(grouped, i))).toEqual([false, true, false, true, false]);
  });

  test("without a group view the lanes stay", () => {
    const rows = plain(renderSidebar(arrangeEntries(list, "alpha", false).list, 1, { offset: 0, height: 30, width: 40, limits: undefined, now: 0 }));
    expect(rows.some((r) => r.includes("Stopped"))).toBe(true);
    expect(rows.some((r) => r.includes("▸ MINE"))).toBe(false);
  });

  test("the title names a decorator's sort and group view", () => {
    expect(workspacesTitle(list, "decor:oli", undefined, "oli")).toBe("Workspaces · by oli · oli groups");
    expect(workspacesTitle(list, "alpha")).toBe("Workspaces · a-z");
  });
});

describe("the group key", () => {
  test("is listed in the help only while a decorator gives groups", () => {
    const keys = (groupKey: boolean) => helpGroups("ws", undefined, { groupKey }).find((g) => g.title === "List")!.entries.map((e) => e.key);
    expect(keys(false)).not.toContain(GROUP_KEY);
    expect(keys(true)).toContain(GROUP_KEY);
  });
});
