import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { ENGINE_KEY, engineErrorStore } from "./engine-error";
import { newErrorCount } from "./engine-error-stats";
import type { HistoryStore } from "./history";
import { metaDir } from "./paths";

// The hint that new internal errors appeared: the sidebar's footer and the Stats footer show it until the errors view has been looked at.

export const errorsSeenFile = () => join(metaDir(), "engine-errors.seen");

/** Errors older than this never raise the hint, seen or not. */
export const HINT_MAX_AGE_MS = 24 * 3_600_000;

/** The hint text for `count` unseen errors; undefined for none. */
export const hintText = (count: number): string | undefined => (count > 0 ? `${count} new internal error${count === 1 ? "" : "s"}: overbridge history --by errors, or the Stats errors view` : undefined);

/** The hint for `store`'s records newer than `seenAt` and the last day. */
export const errorHint = (store: HistoryStore, seenAt: number, now: number): string | undefined => hintText(newErrorCount(store.read(ENGINE_KEY), Math.max(seenAt, now - HINT_MAX_AGE_MS)));

const readSeen = (): number => {
  try {
    return Number(readFileSync(errorsSeenFile(), "utf8")) || 0;
  } catch {
    return 0;
  }
};

/** Marks every error so far as seen: the Stats errors view calls it when shown. Best effort. */
export function markErrorsSeen(now = Date.now()): void {
  try {
    writeFileSync(errorsSeenFile(), String(now), { mode: 0o600 });
  } catch {
    // the hint just stays
  }
}

/** A reader for the sidebar's poll: re-reads the error file only when it changed. */
export function createErrorHintReader(store: HistoryStore = engineErrorStore(), file = join(metaDir(), "engine-errors", `${ENGINE_KEY}.jsonl`)): () => string | undefined {
  let mtime = -1;
  let seenMtime = -1;
  let cached: string | undefined;

  return () => {
    if (!existsSync(file)) return undefined;
    const m = statSync(file).mtimeMs;
    const seen = existsSync(errorsSeenFile()) ? statSync(errorsSeenFile()).mtimeMs : 0;

    if (m !== mtime || seen !== seenMtime) {
      mtime = m;
      seenMtime = seen;
      cached = errorHint(store, readSeen(), Date.now());
    }

    return cached;
  };
}
