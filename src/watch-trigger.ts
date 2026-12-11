import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { selfCommand } from "./paths";
import { readState, withState } from "./state";
import { isDue } from "./stamp";
import { spawnCwd } from "./util";

/** How often the watch tick runs, across every sidebar together. */
export const WATCH_TICK_MS = 60_000;

/** A sidebar's first poll takes a tick this soon after the last one, instead of waiting out `WATCH_TICK_MS`: a restart enrolls and checks every PR at once. Sidebars starting together still share one. */
export const WATCH_STARTUP_MS = 10_000;

/** Take this interval's watch tick, so one sidebar runs it and the others skip. Reads state first, so a sidebar that is not due never takes the lock. */
export function claimWatch(now: number = Date.now(), intervalMs: number = WATCH_TICK_MS): boolean {
  const due = (at: number | undefined) => isDue(at, now, intervalMs);

  if (!due(readState().watchAt)) {
    return false;
  }

  return withState((s) => {
    if (!due(s.watchAt)) {
      return false;
    }

    s.watchAt = now;

    return true;
  });
}

/**
 * Run `overbridge watch tick` detached. A sidebar starts it rather than the server, since a trigger opens tabs and
 * types into panes, which needs the multiplexer session the sidebar runs in.
 */
export function startWatch(): void {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "watch", "tick"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });
  void bounded(proc, timeoutMs("job"));
  proc.unref();
}

/** The sidebar's watch turn: claim the tick when it is due and start it. `watchAt` is the poll's own read of state, so a pane that is not due reads nothing more. */
export function watchTurn(watchAt: number | undefined, now: number = Date.now(), interval: number = WATCH_TICK_MS): void {
  if (isDue(watchAt, now, interval) && claimWatch(now, interval)) {
    startWatch();
  }
}
