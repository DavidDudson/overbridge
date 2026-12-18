import { describe, expect, test } from "bun:test";
import { keyOwner } from "../src/bindings";
import { Action, Keyset, legendOf, resolve } from "../src/keys";
import { rank, type Ranked, type WorkRow } from "../src/pm/worklist";
import { sortRows } from "../src/table-sort";
import { renderWorklist } from "../src/worklist-run";
import { epicCell, nextWorkSort, READY_LABELS, readyLabel, readyOrder, resortTickets, rowKey, SORT_COLUMNS, WORK_COLUMNS } from "../src/worklist-sort";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const row = (id: string, o: Partial<WorkRow> = {}): WorkRow => ({
  repo: "ob",
  id,
  title: `title ${id}`,
  url: `u${id}`,
  status: "todo",
  labels: [],
  blockedBy: [],
  updatedAt: `2026-01-0${id}T00:00:00Z`,
  ...o,
});

// ranked 1, 2, 3, 4 (oldest first); epics: B, none, A, B
const list = rank([row("1", { epic: "ENG-2", epicTitle: "Billing" }), row("2"), row("3", { epic: "ENG-1", epicTitle: "Auth" }), row("4", { epic: "ENG-2", epicTitle: "Billing" })]);
const ids = (rows: readonly { id: string }[]) => rows.map((r) => r.id);

describe("the sort keys", () => {
  test("s steps epic, priority, item, then back to no sort", () => {
    const epic = nextWorkSort(undefined, Action.Sort);
    expect(epic).toEqual({ column: "epic", desc: false });
    const priority = nextWorkSort(epic, Action.Sort);
    expect(priority).toEqual({ column: "priority", desc: false });
    const item = nextWorkSort(priority, Action.Sort);
    expect(item).toEqual({ column: "item", desc: false });
    expect(nextWorkSort(item, Action.Sort)).toBeUndefined();
    expect(nextWorkSort({ ...item!, desc: true }, Action.Sort)).toBeUndefined();
  });

  test("with no ticket in an epic, s starts at priority", () => {
    const priority = nextWorkSort(undefined, Action.Sort, false);
    expect(priority).toEqual({ column: "priority", desc: false });
    expect(nextWorkSort(priority, Action.Sort, false)).toEqual({ column: "item", desc: false });
    expect(nextWorkSort({ column: "item", desc: false }, Action.Sort, false)).toBeUndefined();
  });

  test("< and > step the printed columns and skip priority; S flips any sort; other keys leave it", () => {
    const epic = { column: "epic", desc: false };
    expect(nextWorkSort(undefined, Action.SortNext)?.column).toBe("rank");
    expect(nextWorkSort(undefined, Action.SortPrev)?.column).toBe("title");
    expect(nextWorkSort(epic, Action.SortNext)?.column).toBe("title");
    expect(nextWorkSort({ column: "title", desc: false }, Action.SortNext)?.column).toBe("rank");
    expect(WORK_COLUMNS.map((c) => c.id)).not.toContain("priority");
    expect(nextWorkSort(epic, Action.SortDir)).toEqual({ column: "epic", desc: true });
    expect(nextWorkSort({ column: "priority", desc: false }, Action.SortDir)).toEqual({ column: "priority", desc: true });
    expect(nextWorkSort(epic, Action.Down)).toBe(epic);
  });

  const SORT_KEYS = [["s", Action.Sort], [">", Action.SortNext], ["]", Action.SortNext], ["<", Action.SortPrev], ["[", Action.SortPrev], ["S", Action.SortDir]] as const;

  test.each(SORT_KEYS)("%s is a Tickets key for %s", (key, action) => {
    expect(resolve(Keyset.worklist, key)).toBe(action);
  });

  test.each(SORT_KEYS)("a binding cannot take %s, which the pane uses for %s", (key, action) => {
    expect(keyOwner("tickets", key)).toBe(action);
  });

  test("the shared legend names every sort key", () => {
    expect(legendOf(Keyset.worklist)).toContain("</> column");
    expect(legendOf(Keyset.worklist)).toContain("s sort");
  });

  test("the pane's own legend names s sort and still fits 120 columns with every key it showed before", () => {
    const legend = renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 120 }).map(strip).at(-2) ?? "";

    expect(legend).toContain("s sort");
    expect(legend).toContain("x silence");
    expect(legend).toContain("q quit");
    expect(legend).not.toContain("…");
  });

  test("the detail and frozen views keep s for themselves", () => {
    expect(resolve(Keyset.worklistDetail, "s")).toBeUndefined();
    expect(resolve(Keyset.frozen, "s")).toBeUndefined();
  });
});

describe("sorting Tickets", () => {
  test("no sort keeps the ranked order", () => {
    expect(ids(sortRows(list, WORK_COLUMNS, undefined))).toEqual(["1", "2", "3", "4"]);
  });

  test("by epic groups tickets under their epic title, A to Z, ranked within each, those with none last", () => {
    expect(ids(sortRows(list, WORK_COLUMNS, { column: "epic", desc: false }))).toEqual(["3", "1", "4", "2"]);
    expect(ids(sortRows(list, WORK_COLUMNS, { column: "epic", desc: true }))).toEqual(["1", "4", "3", "2"]);
  });

  test("readiness goes yes, then wip, then no, and the column prints the same words", () => {
    const rows: Array<Pick<Ranked, "ready" | "status">> = [{ ready: true, status: "todo" }, { ready: false, status: "in-progress" }, { ready: false, status: "todo" }];

    expect(rows.map(readyOrder)).toEqual([0, 1, 2]);
    expect(rows.map(readyLabel)).toEqual([...READY_LABELS]);
  });

  test("the epic cell is the epic's title, else its key, else blank, without control characters", () => {
    expect([epicCell({ epic: "ENG-1", epicTitle: "Auth\x1b" }), epicCell({ epic: "ENG-1" }), epicCell({})]).toEqual(["Auth", "ENG-1", ""]);
  });

  test("by priority: the priority field first (p0 first, none last), then the priority class, ties ranked", () => {
    // classes: high (rank 0) for 13 and 15, none otherwise; priorities: p2 on 11, 12, 13, p0 on 14, none on 15
    const classOf = (r: WorkRow) => (r.id === "13" || r.id === "15" ? { name: "high", rank: 0 } : undefined);
    const rows = rank([row("11", { priority: 2 }), row("12", { priority: 2 }), row("13", { priority: 2 }), row("14", { priority: 0 }), row("15")], classOf);
    const sorted = sortRows(rows, SORT_COLUMNS, { column: "priority", desc: false });

    expect(ids(sorted)).toEqual(["14", "13", "11", "12", "15"]);
    expect(ids(sortRows(rows, SORT_COLUMNS, { column: "priority", desc: true }))).toEqual(["15", "11", "12", "13", "14"]);
  });

  test("item keys sort with their numbers as numbers", () => {
    const keys = rank([row("999"), row("1000"), row("12")]);
    expect(sortRows(keys, WORK_COLUMNS, { column: "item", desc: false }).map((r) => r.key)).toEqual(["ob#12", "ob#999", "ob#1000"]);
  });
});

describe("renderWorklist with a sort", () => {
  test("unsorted, the header and title are exactly today's", () => {
    const rows = renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 100 }).map(strip);
    expect(rows[0]).toMatch(/^╭─ Tickets ─+╮$/);
    expect(rows[1]).toBe(`│ ${"   #   ready stream item           epic                     title".padEnd(96)} │`);
  });

  test.each(WORK_COLUMNS.map((c) => [c.id, c.label] as const))("sorted by %s, the header has one ▲ and the title says by %s ▲", (id, label) => {
    const sort = { column: id, desc: false };
    const rows = renderWorklist(sortRows(list, WORK_COLUMNS, sort), { selected: 0, offset: 0, height: 12, width: 100, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", sort }).map(strip);

    expect(rows[1]?.split("▲").length).toBe(2);
    expect(rows[0]).toContain(`Tickets · by ${label} ▲`);
  });

  test("marks the sorted column without moving the others, and names the sort in the title", () => {
    const rows = renderWorklist(sortRows(list, WORK_COLUMNS, { column: "epic", desc: false }), { selected: 0, offset: 0, height: 12, width: 100, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", sort: { column: "epic", desc: false } }).map(strip);
    expect(rows[0]).toContain("Tickets · by epic ▲");
    expect(rows[1]).toBe(`│ ${"   #   ready stream item           epic▲                    title".padEnd(96)} │`);
    expect(rows[2]).toMatch(/3\s+yes\s+s\d+\s+ob#3\s+Auth\s+title 3/);
  });

  test("sorted by priority, no header cell is marked, and the title names the sort both ways", () => {
    const up = renderWorklist(sortRows(list, SORT_COLUMNS, { column: "priority", desc: false }), { selected: 0, offset: 0, height: 12, width: 100, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", sort: { column: "priority", desc: false } }).map(strip);
    const down = renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 100, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", sort: { column: "priority", desc: true } }).map(strip);

    expect(up[1]).toBe(`│ ${"   #   ready stream item           epic                     title".padEnd(96)} │`);
    expect(up[0]).toContain("Tickets · by priority ▲");
    expect(down[1]).not.toMatch(/[▲▼]/);
    expect(down[0]).toContain("Tickets · by priority ▼");
  });

  test("a narrow pane without the epic column still says how it is sorted", () => {
    const rows = renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 60, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", sort: { column: "epic", desc: true } }).map(strip);
    expect(rows[0]).toContain("by epic ▼");
    expect(rows[1]).not.toContain("epic");
  });
});

describe("resortTickets", () => {
  test("a sort key moves the cursor with the ticket it was on", () => {
    // ranked 1, 2, 3, 4; by epic 3, 1, 4, 2: the cursor on ticket 2 (index 1) follows it to index 3
    const next = resortTickets(list, undefined, Action.Sort, 1);

    expect(next.sort).toEqual({ column: "epic", desc: false });
    expect(next.selected).toBe(3);
  });

  test("a ticket with no link is followed by its key", () => {
    const noLinks = rank([row("1", { url: "", epic: "ENG-2", epicTitle: "Billing" }), row("2", { url: "" }), row("3", { url: "", epic: "ENG-1", epicTitle: "Auth" })]);
    const next = resortTickets(noLinks, undefined, Action.Sort, 0);

    expect(rowKey(noLinks[0]!)).toBe("ob#1");
    expect(sortRows(noLinks, WORK_COLUMNS, next.sort)[next.selected]?.id).toBe("1");
  });

  test("a list with no epics starts at priority, and the last s goes back to the ranked list", () => {
    const noEpics = rank([row("1", { priority: 3 }), row("2", { priority: 0 })]);
    const first = resortTickets(noEpics, undefined, Action.Sort, 0);

    expect(first.sort).toEqual({ column: "priority", desc: false });
    // the cursor stays on the ticket it was on: the first ranked one
    expect(sortRows(noEpics, SORT_COLUMNS, first.sort)[first.selected]?.id).toBe(noEpics[0]?.id);
    const back = resortTickets(noEpics, { column: "item", desc: false }, Action.Sort, 0);
    expect(back.sort).toBeUndefined();
  });

  test("another key leaves the sort and the cursor alone", () => {
    expect(resortTickets(list, { column: "epic", desc: false }, Action.Down, 2)).toEqual({ sort: { column: "epic", desc: false }, selected: 2 });
  });
});
