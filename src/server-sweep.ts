import { reportError } from "./engine-error";
import { type JobUse, startMeter } from "./job-meter";

/** What the server's sweep timer does, apart from the server, so tests fake every read. */
export interface SweeperDeps {
  /** Take this interval's sweep (`claimSweep`): sets `mergeSweepAt`, so the sidebar countdown and any fallback sweeper agree. */
  claim: (now: number) => boolean;
  /** The sweep itself: `ob top sweep` refreshes the stale caches, decides from them and starts the removals. Rejects when it fails. */
  sweep: () => Promise<void>;
  now: () => number;
  log: (msg: string) => void;
  /** Record one sweep that took the claim (`history --by jobs`). Optional: a test that does not count them passes none. */
  job?: (ms: number, ok: boolean, use: JobUse) => void;
}

export interface SweepStats {
  /** Sweeps run since the server started. */
  runs: number;
  running: boolean;
  /** When the last sweep started (ms since epoch), 0 before the first. */
  lastAt: number;
  lastMs: number;
  lastError?: string;
}

/**
 * One sweep per `MERGE_SWEEP_MS` for every sidebar together: `tick` is cheap when nothing is due, and a sweep that is still
 * running when the next one is due is skipped, never stacked.
 */
export function createSweeper(deps: SweeperDeps) {
  let running = false;
  const stats: SweepStats = { runs: 0, running: false, lastAt: 0, lastMs: 0 };

  async function tick(): Promise<boolean> {
    if (running) return false;
    const started = deps.now();

    try {
      if (!deps.claim(started)) return false;
    } catch (e) {
      // an unreadable state file must not become an unhandled rejection that takes the server down
      stats.lastError = e instanceof Error ? e.message : String(e);
      deps.log(`sweep claim failed: ${stats.lastError}`);
      reportError("sweep", e, { what: "claim" });

      return false;
    }

    running = true;
    stats.running = true;
    const stop = startMeter();
    let ok = true;

    try {
      await deps.sweep();
      delete stats.lastError;
    } catch (e) {
      stats.lastError = e instanceof Error ? e.message : String(e);
      ok = false;
      deps.log(`sweep failed: ${stats.lastError}`);
      reportError("sweep", e, { what: "sweep" });
    } finally {
      stats.runs += 1;
      stats.lastAt = started;
      stats.lastMs = deps.now() - started;
      deps.job?.(stats.lastMs, ok, stop());
      stats.running = false;
      running = false;
    }

    return true;
  }

  return {
    tick,
    stats: (): SweepStats => ({ ...stats }),
    get busy() {
      return running;
    },
  };
}
