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

/** The rows of docs/gui/parity.json. */
export function parseRows(text: string): ParityRow[] {
  // SAFETY: docs/gui/parity.json is checked in with this type, and the parity test reads every row back.
  return JSON.parse(text) as ParityRow[];
}
