import { type ClaimedWorkspace, idleWorkspaces, lastTurnAt } from "./idle-workspaces";
import type { HistoryStore } from "./history";
import type { ViewDeps } from "./history-report";
import { DEFAULT_USAGE_INTERVAL_SECONDS } from "./project-config";
import { loadRepoConfig, loadRootLayers } from "./config-read";
import { type State, readState } from "./state";
import { defaultLinkSources, readLinks, readSnapshot } from "./stats-links";
import { worktreePath } from "./paths";
import { USAGE_PASS_MS } from "./usage-file";
import { ENGINE_KEY, engineErrorStore } from "./engine-error";
import { gapMsFor, readSeries, usageStore } from "./usage-stats";
import { existsSync } from "node:fs";
import type { WorkingHours } from "./working-hours";

/** The root settings the perf views read, safe to call with a broken config (no prices, default idle days). */
export interface RootPerf {
  prices: ViewDeps["prices"];
  idleDays: number;
  liveExport: boolean;
  usageIntervalSeconds: number;
  workingHours?: WorkingHours | undefined;
}

export function rootPerf(): RootPerf {
  try {
    const l = loadRootLayers();

    return { prices: Object.keys(l.prices).length ? l.prices : undefined, idleDays: l.perf.idleDays, liveExport: l.perf.liveExport, usageIntervalSeconds: l.perf.usageIntervalSeconds, workingHours: l.workingHours };
  } catch {
    return { prices: undefined, idleDays: 7, liveExport: true, usageIntervalSeconds: DEFAULT_USAGE_INTERVAL_SECONDS };
  }
}

/** The shared queue's `max-parallel`, from the first claimed repo's config; undefined when none sets it. */
function maxParallelOf(state: State): number | undefined {
  try {
    for (const [ws, w] of Object.entries(state.workspaces)) {
      for (const repo of Object.keys(w.repos ?? {})) {
        const dir = worktreePath(ws, repo);

        if (existsSync(dir)) return loadRepoConfig(dir, repo).checkQueue.maxParallel;
      }
    }
  } catch {
    // no cap known
  }

  return undefined;
}

/** Prices, links (read offline: claims and the top cache, merged over the kept snapshot) and the queue cap, read now. */
export function defaultViewDeps(): ViewDeps {
  const root = rootPerf();
  let state: State | undefined;

  try {
    state = readState();
  } catch {
    // no state: only snapshots
  }

  return {
    prices: root.prices,
    errors: () => engineErrorStore().read(ENGINE_KEY),
    usage: { series: () => readSeries(usageStore()), gapMs: gapMsFor(Math.max(root.usageIntervalSeconds, USAGE_PASS_MS / 1000)), workingHours: root.workingHours },
    maxParallel: state ? maxParallelOf(state) : undefined,
    links: (ws) => {
      try {
        if (state?.workspaces[ws]) return readLinks(ws, { ...defaultLinkSources(), run: undefined });
      } catch {
        // fall back to the snapshot
      }

      return readSnapshot(ws);
    },
  };
}

/** Claimed workspaces with no turn in `days` days, from state and history. */
export function idleFromState(store: HistoryStore, now: number, days: number, state?: State) {
  let s = state;

  try {
    s ??= readState();
  } catch {
    return [];
  }

  const list: ClaimedWorkspace[] = Object.entries(s.workspaces)
    .filter(([, w]) => Object.keys(w.repos ?? {}).length > 0)
    .map(([ws, w]) => ({ ws, created: w.created, lastTurnAt: lastTurnAt(store.read(ws)), paused: Boolean(w.iceboxed || w.removing) }));

  return idleWorkspaces(list, now, days);
}
