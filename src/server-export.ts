import { ExportMode, type ExportStatus, failed, succeeded } from "./export-status";

/**
 * The server's live stats export: it keeps `<meta>/export/overbridge-stats.jsonl` current, so the analysis repo reads a
 * file instead of running `overbridge stats export`. Pure apart from its deps, so tests fake the clock and every read.
 */

/** How often the server asks whether an export is due. */
export const EXPORT_TICK_MS = 15_000;

/** At most one export per this: a full export re-reads every workspace's history (about 3 s for 150 workspaces). */
export const EXPORT_MIN_INTERVAL_MS = 60_000;

/** How often an export reads `gh` for PR state and lifecycle; the others use the links snapshots. */
export const EXPORT_ONLINE_INTERVAL_MS = 60 * 60_000;

export interface ExporterDeps {
  /** Newest change to the history files (epoch ms): turns and check runs. */
  historyAt: () => number;
  /**
   * Newest change to the links snapshots (epoch ms). Every export rewrites them, so they count only when newer than the
   * last export's end; that catches a removal's snapshot without one export triggering the next.
   */
  linksAt: () => number;
  /** Write the export; resolves with the lines written. */
  run: (mode: ExportMode) => Promise<{ lines: number }>;
  /** Whether `gh` is paused by a rate limit: an online export waits, an offline one still runs. */
  ghPaused: () => boolean;
  readStatus: () => ExportStatus | undefined;
  writeStatus: (status: ExportStatus) => void;
  path: string;
  now: () => number;
  log: (msg: string) => void;
}

export interface ExportStats {
  runs: number;
  running: boolean;
  /** When the last export started (epoch ms), 0 before the first in this server. */
  lastAt: number;
  lastMs: number;
  lastMode?: ExportMode;
  lastError?: string;
}

export interface ExportIntervals {
  minIntervalMs: number;
  onlineIntervalMs: number;
}

/** Which export is due at `now`, or undefined. Pure, so the rules are tested apart from the timer. */
export function dueExport(
  o: { now: number; historyAt: number; linksAt: number; lastStartAt: number; lastEndAt: number; onlineAt: number; ghPaused: boolean },
  intervals: ExportIntervals = { minIntervalMs: EXPORT_MIN_INTERVAL_MS, onlineIntervalMs: EXPORT_ONLINE_INTERVAL_MS },
): ExportMode | undefined {
  if (o.now - o.lastStartAt < intervals.minIntervalMs) {
    return undefined;
  }

  if (!o.ghPaused && o.now - o.onlineAt >= intervals.onlineIntervalMs) {
    return ExportMode.Online;
  }

  const changed = o.lastStartAt === 0 || o.historyAt > o.lastStartAt || o.linksAt > o.lastEndAt;

  return changed ? ExportMode.Offline : undefined;
}

/** One export at a time: a tick while one runs is skipped, never stacked, and a failure waits out the interval like a success. */
export function createExporter(deps: ExporterDeps, intervals?: ExportIntervals) {
  const initial = deps.readStatus();
  let status = initial;
  let lastStartAt = initial?.exportedAt ?? 0;
  let lastEndAt = initial ? initial.exportedAt + initial.durationMs : 0;
  let running = false;
  const stats: ExportStats = { runs: 0, running: false, lastAt: 0, lastMs: 0 };

  async function tick(): Promise<boolean> {
    if (running) {
      return false;
    }

    const now = deps.now();
    const mode = dueExport({ now, historyAt: deps.historyAt(), linksAt: deps.linksAt(), lastStartAt, lastEndAt, onlineAt: status?.onlineAt ?? 0, ghPaused: deps.ghPaused() }, intervals);

    if (mode === undefined) {
      return false;
    }

    running = true;
    stats.running = true;
    lastStartAt = now;

    try {
      const { lines } = await deps.run(mode);
      status = succeeded(status, { path: deps.path, mode, startedAt: now, durationMs: deps.now() - now, lines });
      delete stats.lastError;
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      stats.lastError = error;
      status = failed(status, { path: deps.path, mode, at: now, error });
      deps.log(`stats export (${mode}) failed: ${error}`);
    } finally {
      lastEndAt = deps.now();
      stats.runs += 1;
      stats.lastAt = now;
      stats.lastMs = lastEndAt - now;
      stats.lastMode = mode;
      stats.running = false;
      running = false;
    }

    try {
      if (status) {
        deps.writeStatus(status);
      }
    } catch (e) {
      deps.log(`stats export status not written: ${e instanceof Error ? e.message : String(e)}`);
    }

    return true;
  }

  return {
    tick,
    stats: (): ExportStats => ({ ...stats }),
    get busy() {
      return running;
    },
  };
}
