
import type { ViewDeps } from "./history-report";
import { DEFAULT_USAGE_INTERVAL_SECONDS } from "./project-config";
import { loadRootLayers } from "./config-read";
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
