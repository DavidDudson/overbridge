import { Conversation, ensureAgentPane } from "./agent-keep";
import { agentOf } from "./state";
import { readAgentDetail, readAgentAt, type AgentState } from "./agent-state";
import { CleanupCause } from "./cleanup-log";
import { checkout, createWorkspace, removeWorkspace } from "./commands";
import { getRepo } from "./config";
import { pidAlive } from "./proc";
import { defaultMux, type Mux } from "./mux";
import { isOrchestrationTab } from "./orchestration";
import { findPane } from "./panes";
import { readTurn } from "./gauge";
import { readPrList } from "./prlist-data";
import { defaultReviewDeps, reviewTick } from "./review-env";
import { MAX_PAGE_SIZE } from "./prlist-probe";
import { refreshPrList } from "./prlist-refresh";
import type { PrRow } from "./pr-rows";
import { loadRootLayers, type WatchConfig } from "./project-config";
import { beginRemoval, Landing } from "./remove";
import { ownerRepo } from "./repo-slug";
import { scaffold } from "./scaffold";
import { localStacks, stackOf } from "./stack";
import { typeInto } from "./send";
import { serverRefreshPrList } from "./server-client";
import { isIceboxed, isRemoving, readState, type State, type WatchEntry, withState, type WorkspaceState } from "./state";
import { openTab, TabFocus } from "./tab";
import { claimedCache, gitClean, type TopCache } from "./top";
import { errorMessage, log } from "./util";
import {
  enrollEntry,
  findWatchKey,
  holdsWatchedBranch,
  idleExpired,
  isPaused,
  isResting,
  manualTriggers,
  markFailed,
  matchWatchKey,
  markFired,
  promptFor,
  retryHeld,
  shouldWatch,
  stoppedSinceWatch,
  triggersFor,
  unwatch,
  WATCH_RETRY_MS,
  watchedClaim,
  watchKey,
  type WatchRow,
} from "./watch";

/** The @prs list is trusted for triggers while younger than this; the tick refreshes it first. */
export const WATCH_ROWS_MAX_AGE_MS = 15 * 60_000;

/** The @prs rows a tick reads, and whether they hold every open PR (so a PR missing from them is closed or merged). */
export interface WatchRows {
  rows: PrRow[];
  complete: boolean;
  /** Whether the list searches `slug`'s owner (`github-orgs`); a PR it does not search can never be read from it. */
  covers: (slug: string) => boolean;
}

/** What one tick reads and does; tests fake every part. */
export interface WatchDeps {
  config: () => WatchConfig;
  state: () => State;
  /** The @prs list, or undefined when it is too old or failed: no trigger fires and no entry is dropped then. */
  rows: () => WatchRows | undefined;
  /** The agent's state, when its hook last recorded anything, and when its last turn started (ms). */
  agent: (ws: string) => { state: AgentState | undefined; atMs: number | undefined; turnStartMs?: number | undefined };
  /** No uncommitted, stashed or unpushed work. */
  clean: (ws: string) => boolean;
  cache: (ws: string) => Pick<TopCache, "prsOpen" | "merged" | "title">;
  slug: (repo: string) => string | undefined;
  /** Whether `branch` is a layer of a multi-layer stack: the watch reads one PR, so a stack keeps its session. */
  stacked: (repo: string, branch: string) => boolean;
  /** The tab in view: never removed under the user. */
  focused: () => string | undefined;
  remove: (ws: string) => string | undefined;
  /** Hand `prompt` to `entry`'s workspace: type it, reopen its agent, or recreate the workspace. Returns what it did. */
  deliver: (entry: WatchEntry, prompt: string) => string;
  update: (fn: (s: State) => void) => void;
  now: () => number;
  log: (line: string) => void;
}

/** What a tick did, for `overbridge watch tick` to print and tests to read. */
export interface WatchReport {
  enrolled: string[];
  removed: string[];
  fired: { key: string; prompt: string; outcome: string }[];
  dropped: string[];
}

const iso = (ms: number) => new Date(ms).toISOString();

/** Watch every workspace that has finished with its PR open since the watch first ran. */
function enroll(deps: WatchDeps, state: State, report: WatchReport) {
  const now = deps.now();

  Object.entries(state.workspaces).forEach(([ws, w]) => {
    const claim = watchedClaim(w);

    if (!claim || w.review || isOrchestrationTab(ws) || isRemoving(w) || isIceboxed(w)) {
      return;
    }

    const agent = deps.agent(ws);
    const slug = deps.slug(claim.repo);

    if (!slug || !stoppedSinceWatch(agent.atMs, state.watchSince)) {
      return;
    }

    // an entry stored under another spelling of the owner is the same PR: read and write it under that key
    const key = findWatchKey(state.watching, slug, claim.pr) ?? watchKey(slug, claim.pr);

    if (matchWatchKey(state.unwatched ?? [], slug, claim.pr) || deps.stacked(claim.repo, claim.branch)) {
      return;
    }

    const old = state.watching?.[key];

    if (old && isPaused(old)) {
      return;
    }

    const readFrom = iso(agent.turnStartMs ?? agent.atMs ?? now);

    // already watched from this turn: no git read needed
    if (old && old.ws === ws && (old.noticedAt >= readFrom || (old.turnStartedAt ?? "") >= readFrom)) {
      return;
    }

    const cache = deps.cache(ws);

    if (!shouldWatch({ state: agent.state, prOpen: cache.prsOpen === true && !cache.merged, clean: () => deps.clean(ws) })) {
      return;
    }

    const fresh: Omit<WatchEntry, "since" | "noticedAt"> = { ...claim, slug, ws };

    if (cache.title) fresh.title = cache.title;

    // the resolved kind, so a later change to the root default never respawns this conversation in another agent
    fresh.agent = agentOf(w);

    if (w.launch) fresh.launch = w.launch;
    deps.update((s) => {
      s.watching = { ...s.watching, [key]: enrollEntry(s.watching?.[key], fresh, iso(now), readFrom) };
    });
    report.enrolled.push(key);
  });
}

/** A workspace the watch may act on: there, not being removed and not iceboxed (thaw brings that one back). */
const actionable = (w: WorkspaceState | undefined): w is WorkspaceState => w !== undefined && !w.review && !isRemoving(w) && !isIceboxed(w);

/** Remove each watched workspace that has idled past `watch.idle-minutes` with nothing unsaved, unless it is in view. */
function reap(deps: WatchDeps, state: State, config: WatchConfig, report: WatchReport) {
  Object.values(state.watching ?? {})
    .filter((e) => holdsWatchedBranch(state, e))
    .forEach((e) => {
      const w = state.workspaces[e.ws];

      if (!actionable(w) || isPaused(e) || deps.focused() === e.ws) {
        return;
      }

      const agent = deps.agent(e.ws);

      if (!idleExpired(agent.state, agent.atMs, deps.now(), config.idleMinutes) || !deps.clean(e.ws)) {
        return;
      }

      const refusal = deps.remove(e.ws);
      deps.log(refusal ?? `removing ${e.ws}: watched and idle for ${config.idleMinutes}m`);

      if (!refusal) report.removed.push(e.ws);
    });
}

/** Fire each entry's triggers, and drop entries whose PR left the list (closed or merged) or whose workspace moved to another branch. */
function fire(deps: WatchDeps, state: State, config: WatchConfig, report: WatchReport) {
  const read = deps.rows();

  Object.entries(state.watching ?? {}).forEach(([key, entry]) => {
    const w = state.workspaces[entry.ws];

    if (w && !holdsWatchedBranch(state, entry)) {
      return drop(deps, key, report);
    }

    if (!read) {
      return;
    }

    const row = read.rows.find((r) => r.repo.toLowerCase() === entry.slug.toLowerCase() && r.number === entry.pr);

    // a PR the list never showed (not yours, or another org) cannot be read from it, so only a PR it listed before counts as gone
    if (!row) {
      return entry.seen && read.complete && read.covers(entry.slug) ? drop(deps, key, report) : undefined;
    }

    if (!entry.seen) {
      deps.update((s) => {
        const current = s.watching?.[key];

        if (current) s.watching = { ...s.watching, [key]: { ...current, seen: true } };
      });
    }

    if (isPaused(entry)) {
      return;
    }

    const triggers = triggersFor(entry, row, config.bots);
    const now = deps.now();

    // a removed workspace comes back, an iceboxed or departing one waits, and a running or asking agent finishes first
    if (!triggers.length || retryHeld(entry, now) || (w && (!actionable(w) || !isResting(deps.agent(entry.ws).state)))) {
      return;
    }

    const prompt = promptFor(triggers, row.url);
    const nowIso = iso(now);

    const settle = (next: (current: WatchEntry) => WatchEntry) =>
      deps.update((s) => {
        const current = s.watching?.[key];

        if (current) s.watching = { ...s.watching, [key]: next(current) };
      });

    let outcome: string;

    try {
      outcome = deps.deliver(entry, prompt);
      settle((current) => markFired(current, triggers, nowIso));
    } catch (e) {
      const failure = errorMessage(e);
      settle((current) => markFailed(current, failure, nowIso));
      outcome = `failed: ${failure}; retrying after ${WATCH_RETRY_MS / 60_000}m`;
    }

    deps.log(`${key}: ${outcome}`);
    report.fired.push({ key, prompt, outcome });
  });
}

function drop(deps: WatchDeps, key: string, report: WatchReport) {
  deps.update((s) => {
    unwatch(s, key);
  });
  report.dropped.push(key);
}

/** One watch tick: enroll finished workspaces, remove idle ones, then fire triggers from the @prs list. */
export function watchTick(deps: WatchDeps): WatchReport {
  const config = deps.config();
  const report: WatchReport = { enrolled: [], removed: [], fired: [], dropped: [] };

  if (!config.enabled) {
    return report;
  }

  if (deps.state().watchSince === undefined) {
    const since = deps.now();
    deps.update((s) => {
      s.watchSince ??= since;
    });
  }

  enroll(deps, deps.state(), report);
  reap(deps, deps.state(), config, report);
  fire(deps, deps.state(), config, report);

  return report;
}

/** Send `slug#pr`'s watched workspace its task now and mark the triggers fired, so the next tick does not repeat them; throws when it cannot. */
export function wakeWatched(deps: Pick<WatchDeps, "state" | "agent" | "deliver" | "update" | "now">, slug: string, pr: number, row: WatchRow & Pick<PrRow, "url">): string {
  const state = deps.state();
  const key = findWatchKey(state.watching, slug, pr);
  const entry = key ? state.watching?.[key] : undefined;

  if (!key || !entry) {
    throw new Error(`${watchKey(slug, pr)} is not watched, so it has no workspace to wake`);
  }

  const w = state.workspaces[entry.ws];

  if (w) {
    refuseWake(entry, w, state, deps.agent(entry.ws).state);
  }

  const triggers = manualTriggers(row);
  const outcome = deps.deliver(entry, promptFor(triggers, row.url));
  const nowIso = iso(deps.now());
  deps.update((s) => {
    const current = s.watching?.[key];

    if (current) s.watching = { ...s.watching, [key]: markFired(current, triggers, nowIso) };
  });

  return `${key}: ${outcome}`;
}

/** Throw why `entry`'s live workspace `w` cannot take a wake now. */
function refuseWake(entry: WatchEntry, w: WorkspaceState, state: State, agent: AgentState | undefined) {
  if (w.review) {
    throw new Error(`${entry.ws} is a review environment; the watch never sends it tasks`);
  }

  if (isIceboxed(w)) {
    throw new Error(`${entry.ws} is iceboxed; thaw it first`);
  }

  if (isRemoving(w)) {
    throw new Error(`${entry.ws} is being removed; wake it again once it is gone, and the watch recreates it`);
  }

  if (!holdsWatchedBranch(state, entry)) {
    throw new Error(`${entry.ws} moved off ${entry.branch}; the next watch tick stops watching this PR`);
  }

  if (!isResting(agent)) {
    throw new Error(`${entry.ws}'s agent is ${agent ?? "in an unknown state"}; wake it once it stops`);
  }
}

/** The @prs list when young enough to act on. A list as long as the page size may be cut off, so it never proves a PR closed. */
export function freshRows(now: number, orgs: readonly string[]): WatchRows | undefined {
  const cache = readPrList("prs");

  if (cache.error || !cache.at || now - cache.at > WATCH_ROWS_MAX_AGE_MS) {
    return undefined;
  }

  const owners = new Set(orgs.map((o) => o.toLowerCase()));

  // recent merges ride in the same cache for the panel; to the watch a merged PR is one that left the list
  const open = cache.rows.filter((r) => !r.merged);

  return { rows: open, complete: open.length < MAX_PAGE_SIZE, covers: (slug) => !owners.size || owners.has(slug.split("/")[0]!.toLowerCase()) };
}

/**
 * Hand `prompt` to `entry`'s workspace: type it into a running agent, reopen a closed agent pane or tab on the last
 * conversation, or recreate a removed workspace under the same name on the PR's branch and start it with `--continue`.
 */
export function sendWatchTask(entry: WatchEntry, prompt: string, mux: Mux = defaultMux()): string {
  // outside a session openTab opens nothing and still says ok, so the task would be lost
  if (!mux.inSession()) {
    throw new Error(`no tmux session to open ${entry.ws} in`);
  }

  const w = readState().workspaces[entry.ws];

  if (!w) {
    respawn(entry);
    openOrThrow(entry.ws, prompt, mux);

    return `recreated ${entry.ws} on ${entry.branch}`;
  }

  if (!mux.tabs().includes(entry.ws)) {
    openOrThrow(entry.ws, prompt, mux);

    return `reopened ${entry.ws}'s tab`;
  }

  if (findPane(mux.listPanes(), entry.ws, "claude")) {
    typeInto(entry.ws, prompt, mux);

    return `sent the task to ${agentOf(w)} in ${entry.ws}`;
  }

  if (!ensureAgentPane(entry.ws, { mux }, prompt, Conversation.Continue)) {
    throw new Error(`${entry.ws} has a tab but its agent pane did not open`);
  }

  return `reopened ${entry.ws}'s agent`;
}

/** Open `ws`'s tab in the background on its last conversation with `prompt`; throws when the multiplexer refuses, so the trigger stays unfired. */
function openOrThrow(ws: string, prompt: string, mux: Mux) {
  const r = openTab(ws, prompt, TabFocus.Background, mux, true);

  if (!r.ok) {
    throw new Error(`could not open ${ws}'s tab: ${r.error ?? "no reason given"}`);
  }
}

/** Recreate a removed watched workspace: same name, agent and launch, holding the PR's branch. */
function respawn(entry: WatchEntry) {
  createWorkspace(entry.ws, [], entry.agent);

  try {
    checkout([entry.repo, `#${entry.pr}`], entry.ws);
  } catch (e) {
    removeWorkspace(entry.ws, true);
    throw e;
  }

  if (entry.launch) {
    const launch = entry.launch;
    withState((s) => {
      const w = s.workspaces[entry.ws];

      if (w) s.workspaces[entry.ws] = { ...w, launch };
    });
  }

  scaffold(entry.ws);
}

const slugOf = (repo: string): string | undefined => {
  try {
    return ownerRepo(getRepo(repo).url);
  } catch {
    return undefined;
  }
};

export const defaultWatchDeps = (mux: Mux = defaultMux()): WatchDeps => ({
  config: () => loadRootLayers().watch,
  state: readState,
  rows: () => freshRows(Date.now(), loadRootLayers().githubOrgs),
  agent: (ws) => ({ state: readAgentDetail(ws)?.state, atMs: readAgentAt(ws), turnStartMs: readTurn(ws)?.startedAt }),
  clean: gitClean,
  cache: (ws) => claimedCache(ws),
  slug: slugOf,
  stacked: (repo, branch) => (stackOf(localStacks(repo), branch)?.layers.length ?? 0) > 1,
  focused: () => (mux.inSession() ? mux.currentTab() : undefined),
  remove: (ws) => beginRemoval(ws, { landing: Landing.IfFocused, cause: CleanupCause.Watching }),
  deliver: (entry, prompt) => sendWatchTask(entry, prompt, mux),
  update: (fn) => withState(fn),
  now: Date.now,
  log,
});

/** `overbridge watch tick`: refresh the @prs list (through the server when it answers), then run one tick. */
export async function runWatchTick(): Promise<WatchReport> {
  const deps = defaultWatchDeps();
  const idle: WatchReport = { enrolled: [], removed: [], fired: [], dropped: [] };

  const reviewsOn = loadRootLayers().reviewEnv.enabled;

  if ((!deps.config().enabled && !reviewsOn) || !takeWatchLock(process.pid)) {
    return idle;
  }

  try {
    const report = deps.config().enabled ? await refreshAndTick(deps) : idle;

    if (reviewsOn) await runReviewTick();

    return report;
  } finally {
    releaseWatchLock(process.pid);
  }
}

/** Free the watch tick `pid` holds. */
export function releaseWatchLock(pid: number): void {
  withState((s) => {
    if (s.watchPid === pid) delete s.watchPid;
  });
}

/** `slug#pr`'s open row on the @prs list, matched without case. */
export const openPrRow = (rows: readonly PrRow[], slug: string, pr: number): PrRow | undefined =>
  rows.find((r) => !r.merged && r.number === pr && r.repo.toLowerCase() === slug.toLowerCase());

/** Take the watch tick for `pid` unless a live process holds it, so a slow tick (a respawn's fetch) never overlaps the next. */
export function takeWatchLock(pid: number, alive: (pid: number) => boolean = pidAlive): boolean {
  return withState((s) => {
    if (s.watchPid !== undefined && s.watchPid !== pid && alive(s.watchPid)) {
      return false;
    }

    s.watchPid = pid;

    return true;
  });
}

/** Refresh the @reviews list (through the server when it answers), then open, re-prepare and finish review environments. A failure is logged, never thrown: the watch's own tick has already run. */
async function runReviewTick(): Promise<void> {
  try {
    const served = await serverRefreshPrList("reviews");

    if (!served) await refreshPrList("reviews");
    const r = reviewTick(defaultReviewDeps());
    log(`review: opened ${r.opened.length}, refreshed ${r.refreshed.length}, removed ${r.removed.length}, failed ${r.failed.length}`);
  } catch (e) {
    log(`review: tick failed: ${errorMessage(e)}`);
  }
}

async function refreshAndTick(deps: WatchDeps): Promise<WatchReport> {
  try {
    const served = await serverRefreshPrList("prs");

    if (!served) await refreshPrList("prs");
  } catch (e) {
    log(`watch: @prs refresh failed: ${errorMessage(e)}`);
  }

  return watchTick(deps);
}
