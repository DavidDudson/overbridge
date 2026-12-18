import { isYoung } from "./stamp";
import { hasRootCiGates, loadRootLayers, type RootLayers, rootCiGates } from "./project-config";
import { gatesRegex } from "./ci-checks";
import { gateRows } from "./ci-gate";
import { repoBySlug } from "./config";
import { type PrListCache, type PrListKind, readPrList, writePrList } from "./prlist-data";
import { combinedSignature, MAX_PAGE_SIZE, pageSizeFor, type Probe, readProbe } from "./prlist-probe";
import type { PrRow } from "./pr-rows";
import { readMyPrs, searchQuery } from "./prs-refresh";
import { filterOrgs, mergeRows, REVIEW_PAGE_SIZE, reviewCommand, rowsFromReviews, searchString } from "./review-batch";
import { carrySeenAt } from "./silence";
import { errorMessage, overlapping, run, type RunResult } from "./util";
import { githubLogin } from "./gh-login";
import { isQuiet, type NotifAnswer, type NotifState, probeNotifs, watchedKeys } from "./notif-probe";
import { readNotifState, writeNotifState } from "./notif-state";
import { reportError } from "./engine-error";
import { call, serverDisabled } from "./server-net";
import { dropHints, takeHints } from "./watch-hints";

/** Reading the two PR lists into their caches, with no pane code, so the server's worker can run it. */

/** A list whose probe has not changed is still read in full this often, for what the probe cannot see (a check inside a pending rollup, a bot's comment count). */
export const FULL_MAX_AGE_MS = 10 * 60_000;

type Runner = (cmd: string[]) => RunResult;

export function gateOfSlug(layers: RootLayers, repoOf: (slug: string) => string | undefined = repoBySlug): (slug: string) => RegExp | undefined {
  const known = new Map<string, RegExp | undefined>();

  return (slug) => {
    const key = slug.toLowerCase();

    if (!known.has(key)) {
      known.set(key, gatesRegex(rootCiGates(repoOf(slug), layers, slug.split("/")[0])));
    }

    return known.get(key);
  };
}

function withGates(cache: PrListCache): PrListCache {
  try {
    const layers = loadRootLayers();
    const gateOf = hasRootCiGates(layers) ? gateOfSlug(layers) : () => undefined;

    return { ...cache, rows: gateRows(cache.rows, gateOf) };
  } catch (e) {
    reportError("prlist", e, { what: "ci.gates" });

    return cache;
  }
}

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

/** After a failed notifications call, how long the old probe runs alone. */
export const NOTIF_RETRY_MS = 10 * 60_000;

/** The notification feed's verdict on the open PRs in `rows`. Undefined when it cannot say (off, backing off, a failed call, or PRs it cannot match, as on a GitHub Enterprise host): the caller then runs the old probe. */
function notifVerdict(rows: readonly PrRow[], state: NotifState, now: number, runner: Runner): NotifAnswer | undefined {
  const open = rows.filter((r) => !r.merged);
  const watched = watchedKeys(open.map((r) => r.url));

  if (!loadRootLayers().watch.conditionalPoll || open.length === 0 || watched.size < open.length || now < state.retryAt) {
    return undefined;
  }

  const v = probeNotifs(state, watched, runner, now);

  if (v.kind !== "unusable") {
    return v;
  }

  writeNotifState({ ...state, retryAt: now + NOTIF_RETRY_MS });
  reportError("prlist", new Error(`notifications probe unusable: ${v.reason}`), { what: "notifications probe" });

  return undefined;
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

interface RefreshCtx {
  kind: PrListKind;
  now: number;
  runner: Runner;
  force: boolean;
  old: PrListCache;
  state: NotifState;
}

/** What one read produced; `quiet` is a refresh the notification feed let stand without probing. */
interface ListRead {
  cache: PrListCache;
  notif?: NotifAnswer;
  quiet?: boolean;
}

/** The full read, or the old rows when the probe's signature says nothing changed. */
async function readProbed(ctx: RefreshCtx, notif: NotifAnswer | undefined, hinted: boolean, login: string | undefined): Promise<PrListCache> {
  const { kind, now, runner, force, old } = ctx;
  const orgs = loadRootLayers().githubOrgs;
  const probes = probeList(kind, orgs, runner, login);
  const signature = combinedSignature(probes);

  if (!force && !hinted && notif?.kind !== "changed" && keepRows(old, signature, now)) return { ...old, at: now };

  const pageSizes = probes.map((p) => Math.min(kind === "reviews" ? REVIEW_PAGE_SIZE : MAX_PAGE_SIZE, pageSizeFor(p.count)));
  const rows = carrySeenAt(await readPrs(kind, orgs, runner, pageSizes, login), old.rows, new Date(now).toISOString());

  return { at: now, rows, signature, fullAt: now };
}

/** The feed's verdict, asked only when nothing else already calls for a full read. */
function verdictFor(ctx: RefreshCtx, hinted: boolean): NotifAnswer | undefined {
  const { kind, now, runner, force, old, state } = ctx;

  return kind === "prs" && !force && !hinted && old.error === undefined && old.fullAt !== undefined ? notifVerdict(old.rows, state, now, runner) : undefined;
}

const isStanding = (notif: NotifAnswer, ctx: RefreshCtx): boolean => {
  const { old, now, state } = ctx;

  return isQuiet(notif, state, now, loadRootLayers().watch.reconcileMinutes * 60_000) && old.fullAt !== undefined && now - old.fullAt < FULL_MAX_AGE_MS;
};

async function readList(ctx: RefreshCtx): Promise<ListRead> {
  const { kind, now, runner, old } = ctx;
  const login = kind === "reviews" ? githubLogin(runner) : undefined;
  // webhook deliveries the server received since the last read: each is a change, whatever the feed says
  const hinted = kind === "prs" && loadRootLayers().watch.webhooks.enabled ? takeHints(now).length > 0 : false;
  const notif = verdictFor(ctx, hinted);

  if (notif && isStanding(notif, ctx)) {
    writeNotifState(notif.state);

    return { cache: withGates({ ...old, at: now }), notif, quiet: true };
  }

  if (notif?.kind === "changed") {
    await invalidateNamed(old.rows, notif.prs);
  }

  const cache = await readProbed(ctx, notif, hinted, login);

  return { cache: login ? { ...cache, login } : cache, notif };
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
  const old = readPrList(kind);
  const ctx: RefreshCtx = { kind, now, runner, force: o.force ?? false, old, state: readNotifState() };
  let read: ListRead;

  try {
    read = await readList(ctx);
  } catch (e) {
    // `keepRows` refuses a cache with an error, so the next refresh reads in full
    read = { cache: { ...old, at: now, error: errorMessage(e) } };
  }

  if (read.quiet) {
    writePrList(kind, read.cache);

    return read.cache;
  }

  const cache = withGates(read.cache);

  writePrList(kind, cache);

  // after the read, so a failed or killed one leaves the notification unhandled and the next refresh sees it again
  if (kind === "prs" && cache.error === undefined) {
    writeNotifState({ ...(read.notif?.state ?? readNotifState()), realAt: now });
    dropHints();
  }

  return cache;
}
