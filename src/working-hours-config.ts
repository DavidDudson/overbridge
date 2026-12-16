import { cachedRootLayers, resetRootLayersCache } from "./project-config";
import type { WorkingHours } from "./working-hours";

/** The root config's working hours (`cachedRootLayers`, read at most every 30 s); none when the config is missing or broken. */
export function configuredWorkingHours(now: () => number = Date.now): WorkingHours | undefined {
  return cachedRootLayers(now())?.workingHours;
}

export function resetWorkingHoursCache(): void {
  resetRootLayersCache();
}
