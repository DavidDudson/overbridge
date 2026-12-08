import { reportError } from "./engine-error";
import { errorMessage } from "./util";
import { ExportMode, type ExportStatus, statusAfterFailure, statusAfterSuccess } from "./export-status";

/**
 * The server's live stats export: it keeps `<meta>/export/overbridge-stats.jsonl` current, so a reader can read a file
 * instead of running `overbridge stats export`. Pure apart from its deps, so tests fake the clock and every read.
 */

/** How often the server asks whether an export is due. */
export const EXPORT_TICK_MS = 15_000;

/** At most one export per this: a full export re-reads every workspace's history. */
export const EXPORT_MIN_INTERVAL_MS = 60_000;

/** How often an export reads `gh` for PR state and lifecycle; the others use the links snapshots. */
export const EXPORT_ONLINE_INTERVAL_MS = 60 * 60_000;

/** What the export worker is sent. */
export interface ExportJob {
  mode: ExportMode;
}

/** What the export worker replies with. */
export interface ExportResult {
  lines: number;
}

export interface ExporterDeps {
  /** Newest change to the history files (epoch ms): turns and check runs. */
  historyAt: () => number;
  /**
   * Newest change to the links snapshots (epoch ms). Every export rewrites them, so they count only when newer than the
   * last export's end; that catches a removal's snapshot without one export triggering the next.
   */
  linksAt: () => number;
  run: (mode: ExportMode) => Promise<ExportResult>;
  /** Whether `gh` is paused by a rate limit: an online export waits, an offline one still runs. */
  ghPaused: () => boolean;
  /** The status on disk. Read on every tick, because a full `stats export` by hand writes it too. */
  readStatus: () => ExportStatus | undefined;
  writeStatus: (status: ExportStatus) => void;
  path: string;
  now: () => number;
  log: (msg: string) => void;
}

export interface ExporterCounters {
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

/** Which export is due at `now`, or undefined. `onlineAt` is the last online attempt, failed or not, so a failing one waits out its interval. */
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

const endOf = (s: ExportStatus | undefined): number => (s ? s.exportedAt + s.durationMs : 0);

/** One export at a time: a tick while one runs is skipped, never stacked, and a failure waits out the interval like a success. */
export function createExporter(deps: ExporterDeps, intervals?: ExportIntervals) {
  // what this server attempted; the status on disk may be newer, from an export run by hand
  const attempted = { startAt: 0, endAt: 0, onlineAt: 0 };
  const counters: ExporterCounters = { runs: 0, running: false, lastAt: 0, lastMs: 0 };

  // the status is re-read after the run, so an export by hand that finished during it is built on, not overwritten
  async function runOnce(mode: ExportMode, startedAt: number): Promise<ExportStatus> {
    try {
      const { lines } = await deps.run(mode);
      delete counters.lastError;

      return statusAfterSuccess(deps.readStatus(), { path: deps.path, mode, startedAt, durationMs: deps.now() - startedAt, lines });
    } catch (e) {
      counters.lastError = errorMessage(e);
      deps.log(`stats export (${mode}) failed: ${counters.lastError}`);
      reportError("server.export", e, { what: `stats export (${mode})` });

      return statusAfterFailure(deps.readStatus(), { path: deps.path, mode, at: startedAt, error: counters.lastError });
    }
  }

  async function tick(): Promise<boolean> {
    if (counters.running) {
      return false;
    }

    const now = deps.now();
    const disk = deps.readStatus();
    const lastStartAt = Math.max(attempted.startAt, disk?.exportedAt ?? 0);
    const lastEndAt = Math.max(attempted.endAt, endOf(disk));
    const onlineAt = Math.max(attempted.onlineAt, disk?.onlineAt ?? 0);
    const mode = dueExport({ now, historyAt: deps.historyAt(), linksAt: deps.linksAt(), lastStartAt, lastEndAt, onlineAt, ghPaused: deps.ghPaused() }, intervals);

    if (mode === undefined) {
      return false;
    }

    counters.running = true;
    attempted.startAt = now;

    if (mode === ExportMode.Online) {
      attempted.onlineAt = now;
    }

    const status = await runOnce(mode, now);

    attempted.endAt = deps.now();
    counters.runs += 1;
    counters.lastAt = now;
    counters.lastMs = attempted.endAt - now;
    counters.lastMode = mode;
    counters.running = false;

    try {
      deps.writeStatus(status);
    } catch (e) {
      deps.log(`stats export status not written: ${errorMessage(e)}`);
      reportError("server.export", e, { what: "status not written" });
    }

    return true;
  }

  return {
    tick,
    stats: (): ExporterCounters => ({ ...counters }),
    get busy() {
      return counters.running;
    },
  };
}
