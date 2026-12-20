import { describe, expect, test } from "bun:test";
import {
  compareByDecor,
  type Decor,
  decorError,
  type DecorInput,
  decoratorsGiving,
  decorOf,
  type DecorRecord,
  groupOrder,
  inputKey,
  MIN_RUN_GAP_MS,
  nextGrouping,
  nextSidebarSort,
  NO_GROUP,
  MAX_ERROR_COLS,
  MAX_GROUP_COLS,
  offeredGrouping,
  offeredSort,
  parseRecord,
  parseRefresh,
  parseStarted,
  runDue,
  sidebarSortLabel,
  specsFor,
} from "../src/decorators";
import { type DecoratorSpec } from "../src/project-config";
import { textWidth } from "../src/term";

const spec = (id: string, extra: Partial<DecoratorSpec> = {}): DecoratorSpec => ({ id, run: "x", timeoutSeconds: 10, refreshSeconds: 60, ...extra });

const input = (over: Partial<DecorInput["workspaces"][number]> = {}): DecorInput => ({
  workspaces: [{ name: "ENG-1", item: "ENG-1", title: "ENG-1: one", agent: "busy", lane: "working", repos: [{ repo: "app", branch: "feat/ENG-1-one", pr: 4 }], ...over }],
});

describe("specsFor", () => {
  test("an unset lists is the workspaces list; a set one picks only its lists", () => {
    const cards = spec("cards");
    const both = spec("both", { lists: ["tickets", "prs"] });

    expect(specsFor("workspaces", [cards, both])).toEqual([cards]);
    expect(specsFor("prs", [cards, both])).toEqual([both]);
    expect(specsFor("tickets", [cards, both])).toEqual([both]);
  });
});

describe("record files", () => {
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
