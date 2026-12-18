import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { BUILTIN_GUI_DEFAULT } from "../src/config";
import { blockers, parseRows, renderTable, type ParityRow } from "../tools/gui-parity-lib";

const rows = parseRows(readFileSync("docs/gui/parity.json", "utf8"));
const row = (id: string, status: ParityRow["status"], blocking: boolean): ParityRow => ({ id, surface: id, status, note: "", blocking });

test("only an unfinished blocking row blocks the default", () => {
  const cases: [ParityRow[], string[]][] = [
    [[row("a", "done", true), row("b", "missing", false)], []],
    [[row("a", "partial", true), row("b", "missing", true), row("c", "done", true)], ["a", "b"]],
    [[], []],
  ];

  for (const [input, expected] of cases) expect(blockers(input).map((item) => item.id)).toEqual(expected);
});

test("the built-in default is not the GUI while a blocking row is open", () => {
  expect(BUILTIN_GUI_DEFAULT && blockers(rows).length > 0).toBe(false);
});

test("docs/gui/cutover.md carries the table of parity.json", () => {
  expect(readFileSync("docs/gui/cutover.md", "utf8")).toContain(renderTable(rows));
});
