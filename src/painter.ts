/**
 * The frame writer every pane paints through. A frame is the rows `frame()` in `term.ts` builds, each one led by a
 * cursor move (`ESC[<row>;1H`); the painter writes only the rows that changed since the last frame, wrapped in
 * synchronized-output markers when more than one row changed, so a pane that repaints once a second sends bytes
 * for the one row that moved and the terminal never shows a half-drawn frame. Text that is not in that shape is
 * compared whole. Pure but for the injected `write`: no imports, so the tests need no terminal.
 */

const ESC = "\x1b";

/** Begin and end synchronized output (DEC 2026): a terminal that has no such mode ignores both. */
export const SYNC_BEGIN = `${ESC}[?2026h`;
export const SYNC_END = `${ESC}[?2026l`;

const ROW_START = /(?=\x1b\[\d+;1H)/;
const ROW_HEAD = /^\x1b\[(\d+);1H/;

/** A frame goes out in full at least this often, so a row another writer scribbled over (a child process, a stray escape) heals within it. */
const HEAL_MS = 30_000;

/** What a painter has done, for the render stats and the benchmark. */
export interface PaintStats {
  /** `paint` calls. */
  frames: number;
  /** Frames that wrote nothing: identical to the last. */
  skipped: number;
  /** Writes that reached `write`. */
  writes: number;
  bytes: number;
  /** Rows written, counting a whole-text write as one. */
  rows: number;
  /** Writes that threw. */
  errors: number;
}

export interface PainterOptions {
  /** Wrap multi-row writes in synchronized output. Default true. */
  sync?: boolean;
  /** Row-level diff. False compares and writes whole frames, as before. Default true. */
  rowDiff?: boolean;
  /** Send a full frame at least this often, so a cell something else wrote over heals itself. Default `HEAL_MS`; 0 never. */
  healMs?: number;
  /** The clock `healMs` reads. */
  now?: () => number;
  /** Told after every write attempt, for stats; never allowed to throw into the paint path. `totalRows` is the frame's row count. */
  onFrame?: (written: { bytes: number; rows: number; totalRows: number; ok: boolean }) => void;
  /** Told when `write` throws; the frame is dropped and the next paint writes in full. */
  onError?: (error: Error) => void;
}

/** The rows of `text` by row number, or undefined when it is not made of cursor-positioned rows only. */
function rowsOf(text: string): Map<number, string> | undefined {
  const parts = text.split(ROW_START);
  const rows = new Map<number, string>();

  for (const part of parts) {
    const head = ROW_HEAD.exec(part);

    if (!head) return undefined;
    rows.set(Number(head[1]), part);
  }

  // a row number twice would lose a row in the map: compare that text whole
  return rows.size === parts.length ? rows : undefined;
}

/** The rows of `rows` that differ from `before`, or undefined when the two do not cover the same row numbers. */
function changedRows(rows: Map<number, string>, before: Map<number, string> | undefined): string[] | undefined {
  if (!before || rows.size !== before.size || ![...rows.keys()].every((y) => before.has(y))) return undefined;

  return [...rows].flatMap(([y, row]) => (before.get(y) === row ? [] : [row]));
}

const wrapSync = (on: boolean, text: string): string => (on ? `${SYNC_BEGIN}${text}${SYNC_END}` : text);

/** A writer that sends only what changed since the last frame. `invalidate` makes the next frame go out in full. */
export function createPainter(write: (text: string) => void, opts: PainterOptions = {}) {
  const sync = opts.sync ?? true;
  const rowDiff = opts.rowDiff ?? true;
  const healMs = opts.healMs ?? HEAL_MS;
  const now = opts.now ?? Date.now;
  let lastFullAt = 0;
  let lastText: string | undefined;
  let lastRows: Map<number, string> | undefined;

  const stats: PaintStats = { frames: 0, skipped: 0, writes: 0, bytes: 0, rows: 0, errors: 0 };

  const healDue = () => healMs > 0 && now() - lastFullAt >= healMs;

  const send = (out: string, rows: number, totalRows: number) => {
    stats.writes++;
    stats.bytes += out.length;
    stats.rows += rows;
    let ok = true;

    try {
      write(out);
    } catch (e) {
      ok = false;
      stats.errors++;
      lastText = undefined;
      lastRows = undefined;

      try {
        opts.onError?.(e instanceof Error ? e : new Error(String(e)));
      } catch {
        // a failing error hook must not end the pane either
      }
    }

    try {
      opts.onFrame?.({ bytes: out.length, rows, totalRows, ok });
    } catch {
      // stats are best effort
    }
  };

  return {
    paint(text: string) {
      stats.frames++;

      if (text === lastText) {
        stats.skipped++;

        return;
      }

      const rows = rowDiff ? rowsOf(text) : undefined;
      const before = healDue() ? undefined : lastRows;
      const total = rows?.size ?? 1;
      lastText = text;
      lastRows = rows;

      // the same rows as before: send those that differ
      const changed = rows ? changedRows(rows, before) : undefined;

      if (rows && changed) {
        if (!changed.length) {
          stats.skipped++;

          return;
        }

        send(wrapSync(sync && changed.length > 1, changed.join("")), changed.length, rows.size);

        return;
      }

      lastFullAt = now();
      send(wrapSync(sync && rows !== undefined, text), total, total);
    },
    invalidate() {
      lastText = undefined;
      lastRows = undefined;
    },
    stats: (): PaintStats => ({ ...stats }),
  };
}
