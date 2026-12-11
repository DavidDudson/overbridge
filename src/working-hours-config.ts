import { loadRootLayers } from "./project-config";
import type { WorkingHours } from "./working-hours";

const CACHE_MS = 30_000;

let cached: { at: number; hours: WorkingHours | undefined } | undefined;

export function configuredWorkingHours(now: () => number = Date.now): WorkingHours | undefined {
  const at = now();

  if (cached === undefined || at - cached.at > CACHE_MS || at < cached.at) {
    const read = (): WorkingHours | undefined => {
      try {
        return loadRootLayers().workingHours;
      } catch {
        return undefined;
      }
    };

    cached = { at, hours: read() };
  }

  return cached.hours;
}

export function resetWorkingHoursCache(): void {
  cached = undefined;
}
