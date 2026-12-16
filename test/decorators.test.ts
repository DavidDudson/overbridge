import { describe, expect, test } from "bun:test";
import {
  cleanText,
  compareByDecor,
  type Decor,
  decorError,
  type DecorInput,
  decoratorsGiving,
  decorOf,
  type DecorRecord,
  groupOrder,
  inputKey,
  isDue,
  MAX_BADGE_COLS,
  MAX_BADGES,
  MIN_RUN_GAP_MS,
  nextGrouping,
  nextSidebarSort,
  NO_GROUP,
  offeredSort,
  parseDecoratorOutput,
  parseInputFile,
  parseRecord,
  sidebarSortLabel,
} from "../src/decorators";
import { type DecoratorSpec, rootLayersFrom } from "../src/project-config";
import type { JsonValue } from "../src/json";
import { textWidth } from "../src/term";

const spec = (id: string, extra: Partial<DecoratorSpec> = {}): DecoratorSpec => ({ id, run: "x", timeoutSeconds: 10, refreshSeconds: 60, ...extra });

const input = (over: Partial<DecorInput["workspaces"][number]> = {}): DecorInput => ({
  workspaces: [{ name: "ENG-1", item: "ENG-1", title: "ENG-1: one", agent: "busy", lane: "working", repos: [{ repo: "app", branch: "feat/ENG-1-one", pr: 4 }], ...over }],
});

describe("decorators config", () => {
  test("a list of { id, run } gets its defaults; groups are kept when given", () => {
    const layers = rootLayersFrom({ decorators: [{ id: "oli", run: "oli decorate" }, { id: "team.b", run: "t", "timeout-seconds": 5, "refresh-seconds": 300, groups: ["MINE", "SIDE"] }] }, "config.yml");
    expect(layers.decorators).toEqual([
      { id: "oli", run: "oli decorate", timeoutSeconds: 10, refreshSeconds: 60 },
      { id: "team.b", run: "t", timeoutSeconds: 5, refreshSeconds: 300, groups: ["MINE", "SIDE"] },
    ]);
  });

  test("unset or empty leaves the root layers without the key, as they were", () => {
    expect("decorators" in rootLayersFrom({}, "config.yml")).toBe(false);
    expect("decorators" in rootLayersFrom({ decorators: [] }, "config.yml")).toBe(false);
  });

  test("each problem is named: shape, id, duplicate, limits, unknown keys", () => {
    expect(() => rootLayersFrom({ decorators: "x" }, "config.yml")).toThrow("decorators: expected a list of { id, run, timeout-seconds?, refresh-seconds?, groups? }");
    expect(() => rootLayersFrom({ decorators: [{ id: "-x", run: "r" }] }, "config.yml")).toThrow("decorators[0].id: expected letters, digits, '.', '_' or '-'");
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r" }, { id: "a", run: "s" }] }, "config.yml")).toThrow("decorators[1].id: 'a' is already the id of another decorator");
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r", "timeout-seconds": 500 }] }, "config.yml")).toThrow("decorators[0].timeout-seconds: expected a whole number from 1 to 120 (got 500)");
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r", wat: 1 }] }, "config.yml")).toThrow("decorators[0].wat: unknown key");
    expect(() => rootLayersFrom({ decorators: [{ id: "a" }] }, "config.yml")).toThrow("decorators[0].run: required");
  });
});

describe("parseDecoratorOutput", () => {
  test("keeps each valid row and field, drops the rest; an unknown colour is dropped as a button's is", () => {
    const out = JSON.stringify({
      "ENG-1": { badges: [{ text: "✎ waits on #4321", color: "yellow" }, { text: "x", color: "pink" }, { text: "" }, 7], sort: 0, group: "MINE" },
      "ENG-2": { sort: "high", group: "" },
      "ENG-3": "nope",
      "ENG-4": { sort: -1.5 },
    });

    expect(parseDecoratorOutput(out)).toEqual({ rows: { "ENG-1": { badges: [{ text: "✎ waits on #4321", color: "yellow" }, { text: "x" }], sort: 0, group: "MINE" }, "ENG-4": { sort: -1.5 } } });
  });

  test("text goes on one line without control characters, and long text and many badges are cut", () => {
    const long = "a".repeat(MAX_BADGE_COLS + 10);
    const badges = Array.from({ length: MAX_BADGES + 2 }, (_, i) => ({ text: `b${i}\n\x1b[31mred` }));
    const parsed = parseDecoratorOutput(JSON.stringify({ w: { badges: [{ text: long }, ...badges] } }));
    expect("rows" in parsed && parsed.rows.w?.badges?.length).toBe(MAX_BADGES);
    const rows = "rows" in parsed ? parsed.rows : {};
    expect(textWidth(rows.w!.badges![0]!.text)).toBe(MAX_BADGE_COLS);
    expect(rows.w!.badges![1]!.text).toBe("b0 [31mred");
    expect(cleanText("  a \t b  ", 10)).toBe("a b");
  });

  test("anything but a JSON object is an error; no output is no rows", () => {
    expect(parseDecoratorOutput("not json")).toEqual({ error: "printed something that is not JSON" });
    expect(parseDecoratorOutput("[1]")).toEqual({ error: "expected a JSON object of workspace name to { badges, sort, group }" });
    expect(parseDecoratorOutput("  \n")).toEqual({ rows: {} });
  });
});

describe("record and input files", () => {
  test("a record needs a key, a time and rows; its rows are checked like a run's output", () => {
    expect(parseRecord({ key: "k", at: 5, rows: { w: { sort: 1, badges: [{ text: "x", color: "nope" }] } }, error: "boom" })).toEqual({ key: "k", at: 5, rows: { w: { sort: 1, badges: [{ text: "x" }] } }, error: "boom" });
    expect(parseRecord({ key: "k", rows: {} })).toBeUndefined();
    expect(parseRecord([])).toBeUndefined();
  });

  test("the input file reads back as written, dropping rows without a name or title", () => {
    const given = input();
    const written: JsonValue = JSON.parse(JSON.stringify({ key: "k", input: { workspaces: [...given.workspaces, { name: "x" }] } }));
    expect(parseInputFile(written)).toEqual({ key: "k", input: given });
    expect(parseInputFile({ key: "k" })).toBeUndefined();
  });
});

describe("when a decorator runs", () => {
  test("the key follows names, items, titles and claims, not agent states or lanes, which change every turn", () => {
    const base = inputKey(input());
    expect(inputKey(input({ agent: "done", lane: "stopped" }))).toBe(base);
    expect(inputKey(input({ repos: [{ repo: "app", branch: "feat/ENG-1-one", pr: 5 }] }))).not.toBe(base);
    expect(inputKey(input({ title: "ENG-1: renamed" }))).not.toBe(base);
  });

  test("never ran, asked to, input changed or rows old: due; never twice within the gap", () => {
    const record: DecorRecord = { key: "k", at: 100_000, rows: {} };
    expect(isDue(undefined, "k", 0, 60_000)).toBe(true);
    expect(isDue(record, "k", 100_000 + 59_000, 60_000)).toBe(false);
    expect(isDue(record, "k", 100_000 + 60_000, 60_000)).toBe(true);
    expect(isDue(record, "other", 100_000 + MIN_RUN_GAP_MS, 60_000)).toBe(true);
    expect(isDue(record, "other", 100_000 + MIN_RUN_GAP_MS - 1, 60_000)).toBe(false);
    expect(isDue({ ...record, at: 0 }, "k", 100_000, 60_000)).toBe(true);
  });
});

describe("decorOf and decorError", () => {
  const specs = [spec("a"), spec("b")];

  const records = new Map<string, DecorRecord | undefined>([
    ["a", { key: "k", at: 1, rows: { w: { badges: [{ text: "a1" }, { text: "a2" }, { text: "a3" }], sort: 2, group: "MINE" } } }],
    ["b", { key: "k", at: 1, rows: { w: { badges: [{ text: "b1" }, { text: "b2" }], sort: 1 } }, error: "exited 2: boom" }],
  ]);

  test("merges in config order, keeping each decorator's sort and group by id, and caps the badges", () => {
    expect(decorOf(specs, records, "w")).toEqual({ badges: [{ text: "a1" }, { text: "a2" }, { text: "a3" }, { text: "b1" }], sort: { a: 2, b: 1 }, group: { a: "MINE" } });
    expect(decorOf(specs, records, "nobody")).toBeUndefined();
  });

  test("the first failed decorator gives the footer line", () => {
    expect(decorError(specs, records)).toBe("decorator b: exited 2: boom");
    expect(decorError([spec("a")], records)).toBeUndefined();
  });
});

describe("sorts and groups", () => {
  test("s cycles the built-in modes, then one per decorator that gave a sort; a sort no longer offered falls back", () => {
    expect(nextSidebarSort("age", ["oli"])).toBe("decor:oli");
    expect(nextSidebarSort("decor:oli", ["oli"])).toBe("alpha");
    expect(nextSidebarSort("age", [])).toBe("alpha");
    expect(offeredSort("decor:gone", ["oli"])).toBe("alpha");
    expect(offeredSort("status", [])).toBe("status");
    expect(sidebarSortLabel("decor:oli")).toBe("by oli");
    expect(sidebarSortLabel("age")).toBe("by age");
  });

  test("a decorator's sort puts lower first, cards without one last, ties by name", () => {
    const d = (sort?: number): Decor => ({ badges: [], sort: sort === undefined ? {} : { oli: sort }, group: {} });
    const cards = [{ name: "c", decor: d() }, { name: "b", decor: d(1) }, { name: "a", decor: d(1) }, { name: "z", decor: d(-3) }, { name: "y" }];
    expect(cards.toSorted(compareByDecor("oli")).map((c) => c.name)).toEqual(["z", "a", "b", "c", "y"]);
  });

  test("the group view cycles lanes, then each decorator giving groups; headings follow the config, then by name, then other", () => {
    expect(nextGrouping(undefined, ["a", "b"])).toBe("a");
    expect(nextGrouping("a", ["a", "b"])).toBe("b");
    expect(nextGrouping("b", ["a", "b"])).toBeUndefined();
    expect(nextGrouping(undefined, [])).toBeUndefined();
    expect(groupOrder(["MINE", "REVIEWING", "SIDE"], ["SIDE", "zz", "aa", NO_GROUP, "MINE"])).toEqual(["MINE", "REVIEWING", "SIDE", "aa", "zz", NO_GROUP]);
  });

  test("only decorators that gave a sort or group to some card are offered, in config order", () => {
    const decors: (Decor | undefined)[] = [undefined, { badges: [], sort: { b: 1 }, group: { a: "MINE" } }];
    expect(decoratorsGiving([spec("a"), spec("b")], decors, "sort")).toEqual(["b"]);
    expect(decoratorsGiving([spec("a"), spec("b")], decors, "group")).toEqual(["a"]);
  });
});
