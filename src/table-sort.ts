/**
 * One sort model for every sortable table: the Stats tab's lists and Tickets. A view declares its columns (an id, a label, a kind and a value) and keeps a
 * `SortState` for as long as its pane lives; `sortRows` orders the rows. Pure: no I/O, no terminal.
 */

/** How a column's values compare. Numbers, durations and counts compare numerically; a string compares by locale. */
export const ColumnKind = { Number: "number", Duration: "duration", Count: "count", String: "string" } as const;

export type ColumnKind = (typeof ColumnKind)[keyof typeof ColumnKind];

export interface Column<T> {
  id: string;
  label: string;
  kind: ColumnKind;
  /** Starts oldest-to-newest style: the first press sorts ascending although the values are numbers (a column of ages). */
  startsAsc?: boolean;
  /** The value to compare; undefined sorts last in either direction. */
  value: (row: T) => number | string | undefined;
}

/** The sort in force. A view with no state shows its default order and no marker. */
export interface SortState {
  column: string;
  desc: boolean;
}

/** Numbers start largest first, text starts A to Z. */
export const naturalDesc = (column: Pick<Column<never>, "kind" | "startsAsc">): boolean => column.kind !== ColumnKind.String && !column.startsAsc;

const compare = (kind: ColumnKind, a: number | string, b: number | string): number => (kind === ColumnKind.String ? String(a).localeCompare(String(b)) : Number(a) - Number(b));

/**
 * `rows` ordered by `state`. `rows` is already in the view's default order, and equal (or missing) values keep it, in
 * both directions, so a sort never shuffles ties. No state, or a column the view lacks, returns the default order.
 */
export function sortRows<T>(rows: readonly T[], columns: readonly Column<T>[], state: SortState | undefined): T[] {
  const column = state && columns.find((c) => c.id === state.column);

  if (!state || !column) {
    return [...rows];
  }

  const sign = state.desc ? -1 : 1;

  return rows
    .map((row, index) => ({ row, index, value: column.value(row) }))
    .sort((a, b) => {
      if (a.value === undefined || b.value === undefined) {
        return a.value === b.value ? a.index - b.index : a.value === undefined ? 1 : -1;
      }

      return sign * compare(column.kind, a.value, b.value) || a.index - b.index;
    })
    .map((x) => x.row);
}

const startOf = (column: Column<never> | undefined): SortState | undefined => (column ? { column: column.id, desc: naturalDesc(column) } : undefined);

/** The sort one column to the right (`delta` 1) or left (-1), wrapping; from no sort, the first or last column. */
export function stepColumn<T>(state: SortState | undefined, columns: readonly Column<T>[], delta: 1 | -1): SortState | undefined {
  if (columns.length === 0) {
    return state;
  }

  const at = state ? columns.findIndex((c) => c.id === state.column) : -1;
  const next = at < 0 ? (delta > 0 ? 0 : columns.length - 1) : (at + delta + columns.length) % columns.length;

  return startOf(columns[next]);
}

/** The same column, the other way round. From no sort, the first column's natural direction flipped. */
export function flipDirection<T>(state: SortState | undefined, columns: readonly Column<T>[]): SortState | undefined {
  if (state) {
    return { ...state, desc: !state.desc };
  }

  const first = columns[0];

  return first ? { column: first.id, desc: !naturalDesc(first) } : undefined;
}

/** The next of `presets` (column ids) after the current column, each in its natural direction; the first when the current is not one. */
export function cyclePreset<T>(state: SortState | undefined, columns: readonly Column<T>[], presets: readonly string[]): SortState | undefined {
  const at = state ? presets.indexOf(state.column) : -1;
  const id = presets[(at + 1) % presets.length];

  return startOf(columns.find((c) => c.id === id));
}

export const ASC_MARK = "▲";

export const DESC_MARK = "▼";

/**
 * A header cell that is already padded to its width, with the sort marker put in the padding, so the columns keep their
 * widths: after a left-aligned label, before a right-aligned one. `last` says the cell is the row's last column.
 */
export function markCell(cell: string, label: string, state: SortState | undefined, id: string, last = false): string {
  if (!state || state.column !== id) {
    return cell;
  }

  const mark = state.desc ? DESC_MARK : ASC_MARK;
  const at = cell.indexOf(label);

  if (at < 0) {
    return cell;
  }

  if (cell.length > at + label.length) {
    return cell.slice(0, at + label.length) + mark + cell.slice(at + label.length + 1);
  }

  // no room after the label: a right-aligned cell gives up a leading space, the last column (which has no neighbour) grows
  // by the marker, and any other full cell trades its last letter for it, so the columns keep their widths
  if (at > 0) {
    return cell.slice(0, at - 1) + mark + cell.slice(at);
  }

  return last ? cell + mark : cell.slice(0, -1) + mark;
}

/** `by cpu ▼`, or "" with no sort. For a frame title. */
export function sortTitle<T>(state: SortState | undefined, columns: readonly Column<T>[]): string {
  const column = state && columns.find((c) => c.id === state.column);

  return state && column ? `by ${column.label} ${state.desc ? DESC_MARK : ASC_MARK}` : "";
}

/** The index of the row `key` names in `rows`, else `fallback` clamped into the list: the cursor stays on its row across a re-sort. */
export function keepSelected<T>(rows: readonly T[], key: string | undefined, keyOf: (row: T) => string, fallback: number): number {
  const at = key === undefined ? -1 : rows.findIndex((r) => keyOf(r) === key);

  return at >= 0 ? at : Math.min(fallback, Math.max(0, rows.length - 1));
}
