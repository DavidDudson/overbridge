export type ParityStatus = "done" | "partial" | "missing";

export interface ParityRow {
  id: string;
  surface: string;
  status: ParityStatus;
  note: string;
  /** A row the default must not flip without: tmux users rely on it daily. */
  blocking: boolean;
}

/** The blocking rows the GUI does not yet match. The GUI may be the default only when this is empty. */
export const blockers = (rows: readonly ParityRow[]): ParityRow[] => rows.filter((row) => row.blocking && row.status !== "done");

/** The markdown table docs/gui/cutover.md carries, one line per row. */
export function renderTable(rows: readonly ParityRow[]): string {
  const lines = ["| Surface | Status | Blocks the default | Note |", "|---|---|---|---|"];

  for (const row of rows) lines.push(`| ${row.surface} | ${row.status} | ${row.blocking ? "yes" : "no"} | ${row.note} |`);

  return lines.join("\n");
}

/** The rows of docs/gui/parity.json. */
export function parseRows(text: string): ParityRow[] {
  // SAFETY: docs/gui/parity.json is checked in with this type, and the cutover test reads every row back.
  return JSON.parse(text) as ParityRow[];
}
