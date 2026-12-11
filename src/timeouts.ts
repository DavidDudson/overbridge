import { DEFAULT_TIMEOUT_SECONDS, type TimeoutKind } from "./bounded";
import { countGh } from "./job-meter";
import { loadRootLayers } from "./project-config";

/** How long the root config is trusted before it is read again, so a gh call in a loop never re-parses it. */
const CACHE_MS = 30_000;

let cached: { at: number; seconds: Record<TimeoutKind, number> } | undefined;

/** The limit for `kind` in milliseconds: the root `timeouts` block over the defaults; a broken config gives the defaults. Reading the `gh` limit counts one `gh` call for the job meter. */
export function timeoutMs(kind: TimeoutKind, now: () => number = Date.now): number {
  if (kind === "gh") countGh();

  const at = now();

  if (cached === undefined || at - cached.at > CACHE_MS || at < cached.at) {
    let seconds = { ...DEFAULT_TIMEOUT_SECONDS };

    try {
      seconds = loadRootLayers().timeouts;
    } catch {
      // the limits must never depend on a valid config
    }

    cached = { at, seconds };
  }

  return cached.seconds[kind] * 1000;
}

/** Forget the cached limits (tests). */
export function resetTimeoutCache(): void {
  cached = undefined;
}
