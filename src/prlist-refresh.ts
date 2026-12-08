import { isYoung } from "./stamp";
import { loadRootLayers } from "./project-config";
import { type PrListCache, type PrListKind, readPrList, writePrList } from "./prlist-data";
import { combinedSignature, MAX_PAGE_SIZE, pageSizeFor, type Probe, readProbe } from "./prlist-probe";
import type { PrRow } from "./pr-rows";
import { readMyPrs, searchQuery } from "./prs-refresh";
import { filterOrgs, mergeRows, REVIEW_PAGE_SIZE, reviewCommand, rowsFromReviews, searchString } from "./review-batch";
import { carrySeenAt } from "./silence";
import { errorMessage, overlapping, run, type RunResult } from "./util";
import { githubLogin } from "./gh-login";
import { type NotifAnswer, probeNotifs, quiet, watchedKeys } from "./notif-probe";
import { readNotifState, writeNotifState } from "./notif-state";
import { call, serverDisabled } from "./server-net";

/** Reading the two PR lists into their caches, with no pane code, so the server's worker can run it. */

/** A list whose probe has not changed is still read in full this often, for what the probe cannot see (a check inside a pending rollup, a bot's comment count). */
export const FULL_MAX_AGE_MS = 10 * 60_000;

type Runner = (cmd: string[]) => RunResult;

const firstLine = (r: RunResult) => (r.stderr || r.stdout).trim().split("\n")[0];

/** The owners the reviews tab searches one at a time; no orgs means one search over every owner. */
const reviewOrgs = (orgs: readonly string[]): (string | undefined)[] => (orgs.length ? [...orgs] : [undefined]);

/** The reviews asked of me: one GraphQL search per owner, so each row carries its request, bots, CI and merge state. `pageSizes` sizes each search, in `orgs` order. */
export function readReviews(orgs: readonly string[], runner: Runner = run, pageSizes: readonly number[] = [], login?: string): PrRow[] {
  const me = login ?? githubLogin(runner);

  const lists = reviewOrgs(orgs).map((org, i) => {
    const r = runner(reviewCommand(me, org, pageSizes[i] ?? REVIEW_PAGE_SIZE));

    if (!r.ok) {
      throw new Error(`gh api graphql failed: ${firstLine(r)}`);
    }

    return rowsFromReviews(r.stdout, me);
  });

  return filterOrgs(mergeRows(lists), orgs);
}

/** Read one list in full. `pageSizes` sizes each search. Throws with `gh`'s message when a search fails. */
export async function readPrs(kind: PrListKind, orgs: readonly string[], runner: Runner = run, pageSizes: readonly number[] = [], login?: string): Promise<PrRow[]> {
  return kind === "reviews" ? readReviews(orgs, runner, pageSizes, login) : readMyPrs(orgs, overlapping(runner), pageSizes[0] ?? MAX_PAGE_SIZE);
}

/** Probe each search the full read of `kind` runs, in the same order. */
function probeList(kind: PrListKind, orgs: readonly string[], runner: Runner, login: string | undefined): Probe[] {
  if (kind === "prs") {
    return [readProbe(searchQuery(orgs), runner)];
  }

  return reviewOrgs(orgs).map((org) => readProbe(searchString(login ?? "", org), runner));
}

/** Whether a refresh may keep the cached rows: the probe matches what they were read after, and they are young and whole. */
export const keepRows = (old: PrListCache, signature: string, now: number): boolean =>
  old.error === undefined && old.signature === signature && isYoung(old.fullAt, now, FULL_MAX_AGE_MS);

/** The notification feed's verdict on the open PRs in `rows`, and the state to keep. Undefined when it cannot say: the caller then runs the old probe. */
function notifVerdict(rows: readonly PrRow[], now: number, runner: Runner): NotifAnswer | undefined {
  const open = rows.filter((r) => !r.merged);

  if (!loadRootLayers().watch.conditionalPoll || open.length === 0) {
    return undefined;
  }

  const v = probeNotifs(readNotifState(), watchedKeys(open.map((r) => r.url)), runner, now);

  return v.kind === "unusable" ? undefined : v;
}

/** Drop what the server holds for the PRs the feed named, so the full read that follows is not served from its caches. Best effort. */
async function invalidateNamed(rows: readonly PrRow[], keys: readonly string[]): Promise<void> {
  if (serverDisabled()) return;

  const byRepo = new Map<string, number[]>();

  for (const k of keys) {
    const row = rows.find((r) => `${r.repo.toLowerCase()}#${r.number}` === k);

    if (row) byRepo.set(row.repo, [...(byRepo.get(row.repo) ?? []), row.number]);
  }

  await Promise.all([...byRepo].map(([repo, numbers]) => call("POST", `/gh/invalidate?repo=${encodeURIComponent(repo)}&numbers=${numbers.join(",")}`, { timeoutMs: 800 }).catch(() => undefined)));
}

/**
 * `overbridge prs refresh` / `reviews refresh`: probe the list and read it in full only when the probe changed, the rows
 * are old, the last read failed, or `force` (the user's `r`). A failed read keeps the old rows.
 *
 * For `prs`, a conditional `GET /notifications` (a 304 costs no points) comes first: while it is quiet and a real probe ran
 * within `watch.reconcile-minutes`, the cached rows stand and nothing is probed. A notification for one of the listed PRs
 * invalidates the server's caches for it and forces the full read; an unclear answer runs the old path.
 */
export async function refreshPrList(kind: PrListKind, now = Date.now(), runner: Runner = run, o: { force?: boolean } = {}): Promise<PrListCache> {
  const orgs = loadRootLayers().githubOrgs;
  const old = readPrList(kind);
  let cache: PrListCache;

  try {
    const login = kind === "reviews" ? githubLogin(runner) : undefined;
    const notif = kind === "prs" && !o.force && old.error === undefined && old.fullAt !== undefined ? notifVerdict(old.rows, now, runner) : undefined;
    const reconcile = loadRootLayers().watch.reconcileMinutes * 60_000;

    if (notif && quiet(notif, readNotifState(), now, reconcile) && now - old.fullAt! < FULL_MAX_AGE_MS) {
      writeNotifState(notif.state);
      cache = { ...old, at: now };
      writePrList(kind, cache);

      return cache;
    }

    if (notif?.kind === "changed") {
      await invalidateNamed(old.rows, notif.prs);
    }

    const probes = probeList(kind, orgs, runner, login);
    const signature = combinedSignature(probes);

    if (kind === "prs") {
      writeNotifState({ ...(notif?.state ?? readNotifState()), realAt: now });
    }

    if (!o.force && notif?.kind !== "changed" && keepRows(old, signature, now)) {
      cache = { ...old, at: now };
    } else {
      const pageSizes = probes.map((p) => Math.min(kind === "reviews" ? REVIEW_PAGE_SIZE : MAX_PAGE_SIZE, pageSizeFor(p.count)));
      const rows = carrySeenAt(await readPrs(kind, orgs, runner, pageSizes, login), old.rows, new Date(now).toISOString());
      cache = { at: now, rows, signature, fullAt: now };
    }
  } catch (e) {
    // `keepRows` refuses a cache with an error, so the next refresh reads in full
    cache = { ...old, at: now, error: errorMessage(e) };
  }

  writePrList(kind, cache);

  return cache;
}
