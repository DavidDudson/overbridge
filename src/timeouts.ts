import { DEFAULT_TIMEOUT_SECONDS, type TimeoutKind } from "./bounded";
import { cachedRootLayers, resetRootLayersCache } from "./project-config";

/** The limit for `kind` in milliseconds: the root `timeouts` block over the defaults (`cachedRootLayers`, read at most every 30 s); a broken config gives the defaults. */
export function timeoutMs(kind: TimeoutKind, now: () => number = Date.now): number {
  // the limits must never depend on a valid config
  return (cachedRootLayers(now())?.timeouts ?? DEFAULT_TIMEOUT_SECONDS)[kind] * 1000;
}

/** Forget the cached limits (tests). */
export function resetTimeoutCache(): void {
  resetRootLayersCache();
}
