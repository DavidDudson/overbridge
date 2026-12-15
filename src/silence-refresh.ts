import { isYoung } from "./stamp";
import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { readPrList } from "./prlist-data";
import { readWorklist } from "./worklist-data";
import { scanMentions } from "./mention-scan";
import { metaDir, selfCommand } from "./paths";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { type MentionCache, mentionClaimPath, readMentions, readStore, readStoreForWrite, type Silenceable, silencedNow, type SilenceState, toggled, watchedUrls, writeMentions, writeStore } from "./silence";
import { errorMessage, run, spawnCwd, type RunResult } from "./util";
import { githubLogin } from "./gh-login";
import { serverScanMentions } from "./server-client";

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

type Runner = (cmd: string[]) => RunResult;

/** A scan of an unchanged set still runs this often: an item a tab lists with no update time (a work-list issue) changes unseen. */
export const MENTION_MAX_AGE_MS = 10 * 60_000;

/** The watched URLs with each one's last update as the tabs list it: a new comment changes the update time. */
export const mentionSignature = (urls: readonly string[], rows: readonly Silenceable[]): string => {
  const updated = new Map(rows.map((r) => [r.url, r.updatedAt ?? ""]));

  return urls.map((u) => `${u} ${updated.get(u) ?? ""}`).join("\n");
};

/**
 * Scan every watched URL for a mention and write `mentions.json`. Skipped, keeping the last scan, while no watched item
 * changed and that scan is young and good. A failed scan keeps the last mentions and records why.
 */
export function refreshMentions(now = Date.now(), runner: Runner = run): MentionCache {
  const plan = planScan(now);

  if (plan.kept) return plan.kept;

  let found: Map<string, string> | Error;

  try {
    found = plan.urls.length ? scanMentions(plan.urls, githubLogin(runner), runner) : new Map();
  } catch (e) {
    found = e instanceof Error ? e : new Error(errorMessage(e));
  }

  return recordScan(plan, now, found);
}

/** What the server's scan answers: the mentions, or why it failed. */
export type ServedScan = Map<string, string> | Error;

/**
 * `refreshMentions` with the scan asked of the server first (`POST /refresh/silence`, answered by obd, which reads through its one
 * GitHub client and rate gate). The server not taking it (none running, the route absent, a version mismatch: `ask` resolves
 * undefined) runs the local scan; a scan the server tried and failed is recorded as failed, not repeated against `gh`.
 */
export async function refreshMentionsServed(now = Date.now(), runner: Runner = run, ask: (urls: readonly string[]) => Promise<ServedScan | undefined> = serverScanMentions): Promise<MentionCache> {
  const plan = planScan(now);

  if (plan.kept) return plan.kept;

  if (!plan.urls.length) return recordScan(plan, now, new Map());

  const served = await ask(plan.urls);

  if (served) return recordScan(plan, now, served);

  return refreshMentions(now, runner);
}

interface ScanPlan {
  /** The cache to keep as it is: nothing watched changed since a good, young scan. */
  kept: MentionCache | undefined;
  urls: string[];
  signature: string;
  old: MentionCache;
}

function planScan(now: number): ScanPlan {
  const rows = listedRows();
  const urls = watchedUrls(rows, readStore());
  const signature = mentionSignature(urls, rows);
  const old = readMentions();

  // an item no tab lists (a silenced PR that left the list) has no update time to watch, so its set is scanned every time
  const unseen = urls.some((u) => !rows.some((r) => r.url === u && r.updatedAt));

  return { kept: !unseen && old.error === undefined && old.signature === signature && isYoung(old.at, now, MENTION_MAX_AGE_MS) ? old : undefined, urls, signature, old };
}

/** Write `mentions.json` for a scan's outcome: the merged mentions, or the last ones with the failure. */
function recordScan({ urls, signature, old }: ScanPlan, now: number, found: ServedScan): MentionCache {
  let cache: MentionCache;

  if (found instanceof Error) {
    const { signature: _stale, ...kept } = old;
    cache = { ...kept, at: now, error: found.message };
  } else {
    cache = { at: now, mentions: urls.length ? keepNewest(old.mentions, found, urls) : new Map(), signature };
  }

  writeMentions(cache);

  return cache;
}

/**
 * The newest mention per watched URL, from this scan or the last: the scan reads a fixed window of recent comments,
 * so a mention that has scrolled out of it still counts. URLs no longer watched are dropped.
 */
export function keepNewest(previous: ReadonlyMap<string, string>, found: ReadonlyMap<string, string>, urls: readonly string[]): Map<string, string> {
  return new Map(
    urls.flatMap((url) => {
      const times = [previous.get(url), found.get(url)].flatMap((t) => (t === undefined ? [] : [t]));
      const newest = times.toSorted((a, b) => Date.parse(b) - Date.parse(a))[0];

      return newest === undefined ? [] : [[url, newest] as const];
    }),
  );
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
