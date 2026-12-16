/**
 * The Tickets list's columns and sorts, for the sort model the Stats tables use (`src/table-sort.ts`). The list arrives in
 * `rank()` order, so no sort shows it as before, and a sort keeps that order among equal values. Pure.
 */
import { Action } from "./keys";
import type { Ranked, WorkRow } from "./pm/worklist";
import { type Column, ColumnKind, cyclePreset, flipDirection, keepSelected, type SortState, sortRows, stepColumn } from "./table-sort";
import { stripControl } from "./term";

/** The `ready` column's words, in the order the column sorts them. */
export const READY_LABELS = ["yes", "wip", "no"] as const;

/** Readiness as the `ready` column sorts it: yes, then wip, then no. */
export const readyOrder = (r: Pick<Ranked, "ready" | "status">): 0 | 1 | 2 => (r.ready ? 0 : r.status === "in-progress" ? 1 : 2);

/** The `ready` column's text. */
export const readyLabel = (r: Pick<Ranked, "ready" | "status">): (typeof READY_LABELS)[number] => READY_LABELS[readyOrder(r)];

/** The epic column's text: the epic's title, else its key, else blank. */
export const epicCell = (r: Pick<WorkRow, "epic" | "epicTitle">): string => stripControl(r.epicTitle || r.epic || "");

/** What keeps the cursor on a ticket across a re-sort: its link, else its key. */
export const rowKey = (r: Pick<Ranked, "url" | "key">): string => r.url || r.key;

/** Digit runs padded, so `ENG-999` sorts before `ENG-1000` as text. */
const naturalKey = (key: string): string => key.replace(/\d+/g, (n) => n.padStart(12, "0"));

/** The epic column's text, or undefined for a ticket with none, which sorts last either way. */
const epicOf = (r: Pick<Ranked, "epic" | "epicTitle">): string | undefined => epicCell(r) || undefined;

/** One per printed column, in screen order, so `<`/`>` step left and right. */
export const WORK_COLUMNS: readonly Column<Ranked>[] = [
  { id: "rank", label: "#", kind: ColumnKind.Number, startsAsc: true, value: (r) => r.rank },
  { id: "ready", label: "ready", kind: ColumnKind.Number, startsAsc: true, value: readyOrder },
  { id: "stream", label: "stream", kind: ColumnKind.Number, startsAsc: true, value: (r) => r.stream },
  { id: "item", label: "item", kind: ColumnKind.String, value: (r) => naturalKey(r.key) },
  { id: "epic", label: "epic", kind: ColumnKind.String, value: epicOf },
  { id: "title", label: "title", kind: ColumnKind.String, value: (r) => r.title },
];

/** The most class ranks the priority sort tells apart; a ticket with no class sorts after every class. */
const MAX_CLASS_RANK = 999;

/**
 * A sort `s` offers that is no printed column: the priority field (p0 first, none last), then the priority class, so
 * `overbridge prio`-style class rules order tickets of equal priority. `<`/`>` skip it and no header cell is marked.
 */
export const PRIORITY_COLUMN: Column<Ranked> = { id: "priority", label: "priority", kind: ColumnKind.Number, startsAsc: true, value: (r) => r.prio * (MAX_CLASS_RANK + 1) + Math.min(r.classRank, MAX_CLASS_RANK) };

/** Every sort the pane can be in: the printed columns and the priority sort. */
export const SORT_COLUMNS: readonly Column<Ranked>[] = [...WORK_COLUMNS, PRIORITY_COLUMN];

/** The sorts `s` steps through, in order; after the last, `s` goes back to no sort (the ranked list, as unsorted). */
export const WORK_PRESETS: readonly string[] = ["epic", "priority", "item"];

/** The presets for this list: epic only when some ticket has one, so the first press always changes something. */
const presetsFor = (hasEpic: boolean): readonly string[] => (hasEpic ? WORK_PRESETS : WORK_PRESETS.filter((id) => id !== "epic"));

/**
 * The sort after a sort key: `>`/`<` step the printed columns, `S` flips the sort, `s` takes the next preset and, after
 * the last, no sort; any other action leaves it. `hasEpic` says whether any ticket in the list has an epic.
 */
export function nextWorkSort(state: SortState | undefined, action: Action | undefined, hasEpic = true): SortState | undefined {
  if (action === Action.SortNext) return stepColumn(state, WORK_COLUMNS, 1);

  if (action === Action.SortPrev) return stepColumn(state, WORK_COLUMNS, -1);

  if (action === Action.SortDir) return flipDirection(state, SORT_COLUMNS);

  if (action !== Action.Sort) return state;
  const presets = presetsFor(hasEpic);

  return state && presets.indexOf(state.column) === presets.length - 1 ? undefined : cyclePreset(state, SORT_COLUMNS, presets);
}

/** The sort after a sort key, and the cursor's row in the list it gives. */
export interface Resorted {
  sort: SortState | undefined;
  selected: number;
}

/**
 * A sort key pressed on `rows` (ranked and filtered, before the column sort): the next sort, and the cursor moved so it
 * stays on the ticket it was on.
 */
export function resortTickets(rows: readonly Ranked[], sort: SortState | undefined, action: Action, selected: number): Resorted {
  const chosen = sortRows(rows, SORT_COLUMNS, sort)[selected];
  const next = nextWorkSort(sort, action, rows.some((r) => epicCell(r) !== ""));
  const key = chosen && rowKey(chosen);

  return { sort: next, selected: keepSelected(sortRows(rows, SORT_COLUMNS, next), key, rowKey, selected) };
}
