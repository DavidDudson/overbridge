import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { readPrList } from "./prlist-data";
import { readWorklist } from "./worklist-data";
import { metaDir, selfCommand } from "./paths";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { mentionClaimPath, readMentions, readStoreForWrite, type Silenceable, silencedNow, type SilenceState, toggled, writeStore } from "./silence";
import { errorMessage, spawnCwd } from "./util";

/** The silence store's I/O against the list caches: the scan that `overbridge silence refresh` runs, and the pane toggle. */

/** The least time between two mention scans a pane starts. */
export const MENTION_REFRESH_MS = 30_000;

/** Every row the three tabs list, as silence reads it. */
export function listedRows(): Silenceable[] {
  return [...readPrList("prs").rows.filter((r) => !r.merged), ...readPrList("reviews").rows, ...readWorklist().rows];
}

/** The URLs every tab lists, or undefined while any list has never been read, when pruning would drop that list's silences. */
export function listedUrls(): Set<string> | undefined {
  const lists = [readPrList("prs"), readPrList("reviews"), readWorklist()];

  return lists.some((l) => l.at === 0) ? undefined : new Set(lists.flatMap((l) => l.rows.filter((r) => !("merged" in r && r.merged)).map((r) => r.url)));
}

/** Flip `item`'s silence and save it; returns the state it now has. */
export function toggleSilence(item: Silenceable, now = new Date()): SilenceState {
  const store = readStoreForWrite();
  const next = toggled(store, item, readMentions().mentions, now.toISOString(), listedUrls());
  writeStore(next);

  return next.get(item.url)?.state ?? "unsilenced";
}

/** `toggleSilence` as a pane footer: `silenced <label>`, or the error when the store could not be written. */
export function toggleMessage(item: Silenceable, label: string): string {
  try {
    return `${toggleSilence(item)} ${label}`;
  } catch (e) {
    return `error: could not save the silence for ${label}: ${errorMessage(e)}`;
  }
}

/** The URLs of `rows` silenced now, for a view to dim. */
export function silencedSet(rows: readonly Silenceable[]): Set<string> {
  const silenced = silencedNow();

  return new Set(rows.flatMap((r) => (silenced(r) ? [r.url] : [])));
}

/** The last mention scan's failure as a pane footer, or empty when it worked. */
export function mentionScanError(): string {
  const { error } = readMentions();

  return error ? `error: mention scan failed: ${error}` : "";
}

const spawnDetached = (cmd: string[]) => {
  void bounded(Bun.spawn({ cmd, cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }), timeoutMs("job")).catch(() => undefined);
};

/** When a pane last claimed a scan (ms); 0 when none has. */
function claimedAt(): number {
  try {
    return Number(readFileSync(mentionClaimPath(), "utf8")) || 0;
  } catch {
    return 0;
  }
}

/** Starts `overbridge silence refresh` in the background, at most once per `MENTION_REFRESH_MS`; returns a pane footer when it could not. */
export function spawnMentionRefresh(now = Date.now(), spawn: (cmd: string[]) => void = spawnDetached): string {
  if (now - Math.max(readMentions().at, claimedAt()) < MENTION_REFRESH_MS) return "";

  try {
    // claim the window before the scan runs, so panes that refresh together start one scan, not one each
    mkdirSync(metaDir(), { recursive: true });
    writeFileSync(mentionClaimPath(), String(now));
  } catch (e) {
    return `error: could not start the mention scan: ${errorMessage(e)}`;
  }

  spawn([...selfCommand(), "silence", "refresh"]);

  return "";
}
