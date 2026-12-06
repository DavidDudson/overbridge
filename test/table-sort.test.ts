import { describe, expect, test } from "bun:test";
import { ASC_MARK, type Column, ColumnKind, cyclePreset, DESC_MARK, flipDirection, keepSelected, markCell, sortRows, sortTitle, stepColumn } from "../src/table-sort";

interface Row {
  name: string;
  n?: number;
  ms?: number;
  c: number;
}

const COLUMNS: readonly Column<Row>[] = [
  { id: "name", label: "name", kind: ColumnKind.String, value: (r) => r.name },
  { id: "n", label: "n", kind: ColumnKind.Number, value: (r) => r.n },
  { id: "ms", label: "time", kind: ColumnKind.Duration, value: (r) => r.ms },
  { id: "c", label: "count", kind: ColumnKind.Count, value: (r) => r.c },
  { id: "age", label: "age", kind: ColumnKind.Duration, startsAsc: true, value: (r) => r.ms },
];

const ROWS: Row[] = [
  { name: "b", n: 2.5, ms: 90_000, c: 10 },
  { name: "a", n: 10, ms: 5_000, c: 2 },
  { name: "c", n: 1, ms: 600_000, c: 10 },
  { name: "d", c: 7 },
];

const names = (rows: readonly Row[]) => rows.map((r) => r.name).join("");

describe("sortRows", () => {
  test("no state, or an unknown column, keeps the default order", () => {
    expect(names(sortRows(ROWS, COLUMNS, undefined))).toBe("bacd");
    expect(names(sortRows(ROWS, COLUMNS, { column: "nope", desc: true }))).toBe("bacd");
  });

  test("a string column compares by text, both ways", () => {
    expect(names(sortRows(ROWS, COLUMNS, { column: "name", desc: false }))).toBe("abcd");
    expect(names(sortRows(ROWS, COLUMNS, { column: "name", desc: true }))).toBe("dcba");
  });

  test("a number column compares numerically, not as text (10 is above 2.5)", () => {
    expect(names(sortRows(ROWS, COLUMNS, { column: "n", desc: true }))).toBe("abcd");
    expect(names(sortRows(ROWS, COLUMNS, { column: "n", desc: false }))).toBe("cbad");
  });

  test("a duration column compares by milliseconds", () => {
    expect(names(sortRows(ROWS, COLUMNS, { column: "ms", desc: true }))).toBe("cbad");
    expect(names(sortRows(ROWS, COLUMNS, { column: "ms", desc: false }))).toBe("abcd");
  });

  test("a count column compares numerically", () => {
    expect(sortRows(ROWS, COLUMNS, { column: "c", desc: true }).map((r) => r.c)).toEqual([10, 10, 7, 2]);
  });

  test("a row with no value sorts last in either direction", () => {
    expect(sortRows(ROWS, COLUMNS, { column: "n", desc: true }).at(-1)?.name).toBe("d");
    expect(sortRows(ROWS, COLUMNS, { column: "n", desc: false }).at(-1)?.name).toBe("d");
  });

  test("ties keep the default order in both directions, so a sort never shuffles equal rows", () => {
    // b and c both have count 10: b came first in the default order
    expect(names(sortRows(ROWS, COLUMNS, { column: "c", desc: true }))).toBe("bcda");
    expect(names(sortRows(ROWS, COLUMNS, { column: "c", desc: false }))).toBe("adbc");
  });

  test("it does not change its input", () => {
    const copy = [...ROWS];
    sortRows(ROWS, COLUMNS, { column: "name", desc: true });
    expect(ROWS).toEqual(copy);
  });
});

describe("stepColumn, flipDirection and cyclePreset", () => {
  test("from no sort, next is the first column and previous the last", () => {
    expect(stepColumn(undefined, COLUMNS, 1)).toEqual({ column: "name", desc: false });
    expect(stepColumn(undefined, COLUMNS, -1)).toEqual({ column: "age", desc: false });
  });

  test("each column starts in its natural direction: text A to Z, numbers largest first, ages newest first", () => {
    expect(stepColumn({ column: "name", desc: false }, COLUMNS, 1)).toEqual({ column: "n", desc: true });
    expect(stepColumn({ column: "c", desc: true }, COLUMNS, 1)).toEqual({ column: "age", desc: false });
  });

  test("it wraps both ways", () => {
    expect(stepColumn({ column: "age", desc: false }, COLUMNS, 1)?.column).toBe("name");
    expect(stepColumn({ column: "name", desc: false }, COLUMNS, -1)?.column).toBe("age");
  });

  test("a view with no columns keeps its state", () => {
    expect(stepColumn(undefined, [], 1)).toBeUndefined();
  });

  test("flipping reverses the direction of the same column", () => {
    expect(flipDirection({ column: "n", desc: true }, COLUMNS)).toEqual({ column: "n", desc: false });
    expect(flipDirection(undefined, COLUMNS)).toEqual({ column: "name", desc: true });
  });

  test("a preset cycle goes round the presets and falls back to the first when the column is not one", () => {
    const presets = ["ms", "c", "n"];
    expect(cyclePreset({ column: "ms", desc: true }, COLUMNS, presets)).toEqual({ column: "c", desc: true });
    expect(cyclePreset({ column: "n", desc: true }, COLUMNS, presets)).toEqual({ column: "ms", desc: true });
    expect(cyclePreset({ column: "name", desc: false }, COLUMNS, presets)).toEqual({ column: "ms", desc: true });
    expect(cyclePreset(undefined, COLUMNS, presets)?.column).toBe("ms");
  });
});

describe("markCell", () => {
  test("a left-aligned label gets the marker in its padding, so the width stays", () => {
    const cell = markCell("name".padEnd(8), "name", { column: "name", desc: false }, "name");
    expect(cell).toBe(`name${ASC_MARK}   `);
    expect(cell.length).toBe(8);
  });

  test("a right-aligned label gets it before the label", () => {
    const cell = markCell("cpu".padStart(6), "cpu", { column: "cpu", desc: true }, "cpu");
    expect(cell).toBe(`  ${DESC_MARK}cpu`);
    expect(cell.length).toBe(6);
  });

  test("another column, or no sort, leaves the cell alone", () => {
    expect(markCell("name  ", "name", { column: "n", desc: true }, "name")).toBe("name  ");
    expect(markCell("name  ", "name", undefined, "name")).toBe("name  ");
  });

  test("a label that fills its cell: the last column grows by the marker, a right-aligned one takes a leading space, another trades its last letter", () => {
    expect(markCell("command", "command", { column: "command", desc: false }, "command", true)).toBe(`command${ASC_MARK}`);
    expect(markCell(" ab", "ab", { column: "ab", desc: false }, "ab")).toBe(`${ASC_MARK}ab`);
    expect(markCell("turns", "turns", { column: "turns", desc: true }, "turns")).toBe(`turn${DESC_MARK}`);
  });
});

describe("sortTitle and keepSelected", () => {
  test("the title names the column and the direction", () => {
    expect(sortTitle({ column: "ms", desc: true }, COLUMNS)).toBe(`by time ${DESC_MARK}`);
    expect(sortTitle(undefined, COLUMNS)).toBe("");
    expect(sortTitle({ column: "nope", desc: true }, COLUMNS)).toBe("");
  });

  test("the cursor follows its row to the new place", () => {
    expect(keepSelected(["c", "a", "b"], "b", (k) => k, 0)).toBe(2);
  });

  test("a row that is gone leaves the cursor where it was, kept in range", () => {
    expect(keepSelected(["a", "b"], "z", (k) => k, 5)).toBe(1);
    expect(keepSelected([], undefined, (k) => k, 3)).toBe(0);
  });
});
