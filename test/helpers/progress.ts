import { Cell, STAGES, type BarCell, type Progress, type Stage } from "../../src/progress";

const LOOK: Record<Cell, BarCell> = {
  [Cell.Done]: { glyph: "■", color: "green" },
  [Cell.Clean]: { glyph: "▪", color: "green" },
  [Cell.Running]: { glyph: "■", color: "yellow" },
  [Cell.Failed]: { glyph: "■", color: "red" },
  [Cell.Pending]: { glyph: "□", color: "grey" },
  [Cell.Skipped]: { glyph: "▪", color: "grey" },
  [Cell.NotApplicable]: { glyph: "▪", color: "grey" },
};

/** The bar's group boundaries: a separator comes before the cell at each of these positions. */
const GROUP_STARTS: readonly number[] = [6, 9, 13];

/** A progress as the server sends it, for tests: `cells` lists the cells from the first stage on, the rest pending; the bar is drawn the way the server draws it. */
export function progressStub(current: Stage, cells: readonly Cell[] = [], text = ""): Progress {
  const all = STAGES.map((_, index) => cells[index] ?? Cell.Pending);
  const bar = all.flatMap((cell, index): BarCell[] => (GROUP_STARTS.includes(index) ? [{ glyph: "│", color: "grey" }, LOOK[cell]] : [LOOK[cell]]));

  // SAFETY: the entries pair every stage in STAGES with a cell, so the object has each Stage key once
  return { cells: Object.fromEntries(STAGES.map((stage, index) => [stage, all[index]])) as Record<Stage, Cell>, current, mergeable: false, closed: false, text, bar };
}
