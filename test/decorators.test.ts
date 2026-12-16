import { describe, expect, test } from "bun:test";
import {
  cleanText,
  compareByDecor,
  listsOf,
  specsFor,
  type Decor,
  decorError,
  type DecorInput,
  decoratorsGiving,
  decorOf,
  type DecorRecord,
  groupOrder,
  inputKey,
  MAX_BADGE_COLS,
  MAX_BADGES,
  MIN_RUN_GAP_MS,
  nextGrouping,
  nextSidebarSort,
  NO_GROUP,
  MAX_ERROR_COLS,
  MAX_GROUP_COLS,
  offeredGrouping,
  offeredSort,
  parseDecoratorOutput,
  parseInputFile,
  parseRecord,
  parseRefresh,
  parseStarted,
  runDue,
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
    expect(() => rootLayersFrom({ decorators: "x" }, "config.yml")).toThrow("decorators: expected a list of { id, run, timeout-seconds?, refresh-seconds?, groups?, lists? }");
    expect(() => rootLayersFrom({ decorators: [{ id: "-x", run: "r" }] }, "config.yml")).toThrow("decorators[0].id: expected letters, digits, '.', '_' or '-'");
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r" }, { id: "a", run: "s" }] }, "config.yml")).toThrow("decorators[1].id: 'a' is already the id of another decorator");
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r", "timeout-seconds": 500 }] }, "config.yml")).toThrow("decorators[0].timeout-seconds: expected a whole number from 1 to 120 (got 500)");
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r", wat: 1 }] }, "config.yml")).toThrow("decorators[0].wat: unknown key");
    expect(() => rootLayersFrom({ decorators: [{ id: "a" }] }, "config.yml")).toThrow("decorators[0].run: required");
  });

  test("lists: unset is the sidebar's workspaces; each list once, from the three, at least one", () => {
    const layers = rootLayersFrom({ decorators: [{ id: "cards", run: "r" }, { id: "both", run: "r", lists: ["tickets", "prs"] }] }, "config.yml");
    expect(layers.decorators?.map((d) => d.lists)).toEqual([undefined, ["tickets", "prs"]]);
    expect(layers.decorators?.map((d) => listsOf(d))).toEqual([["workspaces"], ["tickets", "prs"]]);
    expect(specsFor("prs", layers.decorators ?? []).map((d) => d.id)).toEqual(["both"]);
    expect(specsFor("workspaces", layers.decorators ?? []).map((d) => d.id)).toEqual(["cards"]);
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r", lists: ["board"] }] }, "config.yml")).toThrow('decorators[0].lists: expected workspaces, tickets, prs (got "board")');
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r", lists: ["prs", "prs"] }] }, "config.yml")).toThrow("decorators[0].lists: 'prs' is listed twice");
    expect(() => rootLayersFrom({ decorators: [{ id: "a", run: "r", lists: [] }] }, "config.yml")).toThrow("decorators[0].lists: expected at least one of workspaces, tickets, prs");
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

  test("fields: names and values cleaned and cut, a number as text, junk left out, three at most", () => {
    const out = JSON.stringify({
      "https://github.com/o/r/pull/2": { fields: { pr: "#4353", "a very long column name": "x", size: 3, bad: { no: 1 }, "": "y", qa: "a value far too long to keep whole", more: "dropped" } },
      "ENG-1": { fields: "nope" },
    });

    expect(parseDecoratorOutput(out)).toEqual({ rows: { "https://github.com/o/r/pull/2": { fields: { pr: "#4353", "a very long…": "x", size: "3" } } } });
    expect(parseDecoratorOutput(JSON.stringify({ k: { fields: { qa: "a value far too long to keep whole" } } }))).toEqual({ rows: { k: { fields: { qa: "a value far too…" } } } });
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
    expect(parseDecoratorOutput("[1]")).toEqual({ error: "expected a JSON object of row key to { badges, sort, group, fields }" });
    expect(parseDecoratorOutput("  \n")).toEqual({ rows: {} });
  });
});

describe("record and input files", () => {
  test("a record needs a key, a time and rows; its rows are checked like a run's output", () => {
    expect(parseRecord({ key: "k", at: 5, rows: { w: { sort: 1, badges: [{ text: "x", color: "nope" }] } }, error: "boom" })).toEqual({ key: "k", at: 5, rows: { w: { sort: 1, badges: [{ text: "x" }] } }, error: "boom" });
    expect(parseRecord({ key: "k", rows: {} })).toBeUndefined();
    expect(parseRecord([])).toBeUndefined();
  });

  test("a record's error is a command's stderr: no control sequence reaches the footer, and it is cut to one short line", () => {
    const raw = { key: "k", at: 5, rows: {}, error: "exited 1: \x1b]52;c;cHduZWQ=\x07bad \x1b[31mred\x1b[0m\rover" };
    const error = parseRecord(raw)?.error ?? "";
    expect(error).not.toMatch(/[\x00-\x1f\x7f]/);
    expect(error).toStartWith("exited 1:");
    expect(textWidth(parseRecord({ ...raw, error: "x".repeat(500) })?.error ?? "")).toBe(MAX_ERROR_COLS);
    expect(parseRecord({ ...raw, error: "\x1b\x07\r" })).not.toHaveProperty("error");
  });

  test("a start and a refresh read back from their files, and anything else is none", () => {
    expect(parseStarted({ key: "k", at: 5 })).toEqual({ key: "k", at: 5 });
    expect(parseStarted({ key: "k" })).toBeUndefined();
    expect(parseRefresh({ at: 9 })).toBe(9);
    expect(parseRefresh({ at: "soon" })).toBeUndefined();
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

  test("never started, input changed or the start is old: due; never twice within the gap", () => {
    const last = { key: "k", at: 100_000 };
    expect(runDue(undefined, "k", 0, 60_000)).toBe(true);
    expect(runDue(last, "k", 100_000 + 59_000, 60_000)).toBe(false);
    expect(runDue(last, "k", 100_000 + 60_000, 60_000)).toBe(true);
    expect(runDue(last, "other", 100_000 + MIN_RUN_GAP_MS, 60_000)).toBe(true);
    expect(runDue(last, "other", 100_000 + MIN_RUN_GAP_MS - 1, 60_000)).toBe(false);
  });

  test("a refresh asked for at or after the last start makes it due, after the gap; one asked before it does not", () => {
    const last = { key: "k", at: 100_000 };
    expect(runDue(last, "k", 100_000 + MIN_RUN_GAP_MS, 60_000, 100_000 + 1)).toBe(true);
    expect(runDue(last, "k", 100_000 + 1_000, 60_000, 100_000 + 500)).toBe(false);
    expect(runDue(last, "k", 100_000 + MIN_RUN_GAP_MS, 60_000, 99_000)).toBe(false);
  });

  test("a start stamped ahead of now (the clock stepped back) counts as long ago, so a changed input does not wait for the clock", () => {
    const ahead = { key: "k", at: 100_000 + 3_600_000 };
    expect(runDue(ahead, "other", 100_000, 60_000)).toBe(true);
    expect(runDue(ahead, "k", 100_000, 60_000)).toBe(true);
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
  test("s cycles the built-in modes, then one per decorator that gave a sort; a sort whose decorator is removed falls back", () => {
    expect(nextSidebarSort("age", ["oli"])).toBe("decor:oli");
    expect(nextSidebarSort("decor:oli", ["oli"])).toBe("alpha");
    expect(nextSidebarSort("age", [])).toBe("alpha");
    expect(offeredSort("decor:gone", ["oli"])).toBe("alpha");
    expect(offeredSort("status", [])).toBe("status");
    // configured but gave no sort this run (a fetch that failed quietly): the view stays
    expect(offeredSort("decor:oli", ["oli"])).toBe("decor:oli");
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

  test("the config's groups are cleaned and cut as a printed group is, and each heads once", () => {
    const long = "G".repeat(40);
    const order = groupOrder(["MINE", " MINE ", "A\nB", long, "", NO_GROUP], [long.slice(0, MAX_GROUP_COLS - 1)]);
    expect(order.filter((g) => g === "MINE")).toEqual(["MINE"]);
    expect(order).toContain("A B");
    expect(order.every((g) => textWidth(g) <= MAX_GROUP_COLS)).toBe(true);
    expect(order).not.toContain("");
    expect(order.at(-1)).toBe(NO_GROUP);
    expect(order.filter((g) => g === NO_GROUP)).toHaveLength(1);
  });

  test("a group view stays while its decorator is configured, and goes back to the lanes once it is removed", () => {
    expect(offeredGrouping("oli", ["oli", "x"])).toBe("oli");
    expect(offeredGrouping("oli", ["x"])).toBeUndefined();
    expect(offeredGrouping(undefined, ["oli"])).toBeUndefined();
  });

  test("only decorators that gave a sort or group to some card are offered, in config order", () => {
    const decors: (Decor | undefined)[] = [undefined, { badges: [], sort: { b: 1 }, group: { a: "MINE" } }];
    expect(decoratorsGiving([spec("a"), spec("b")], decors, "sort")).toEqual(["b"]);
    expect(decoratorsGiving([spec("a"), spec("b")], decors, "group")).toEqual(["a"]);
  });
});
