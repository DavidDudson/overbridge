import { Conversation, ensureAgentPane } from "./agent-keep";
import { agentOf } from "./state";
import { readAgentDetail, readAgentAt, type AgentState } from "./agent-state";
import { CleanupCause } from "./cleanup-log";
import { checkout, createWorkspace, removeWorkspace } from "./commands";
import { getRepo } from "./config";
import { defaultMux, type Mux } from "./mux";
import { isOrchestrationTab } from "./orchestration";
import { findPane } from "./panes";
import { readPrList } from "./prlist-data";
import { MAX_PAGE_SIZE } from "./prlist-probe";
import { refreshPrList } from "./prlist-refresh";
import type { PrRow } from "./pr-rows";
import { loadRootLayers, type WatchConfig } from "./project-config";
import { beginRemoval, Landing } from "./remove";
import { ownerRepo } from "./repo-slug";
import { scaffold } from "./scaffold";
import { typeInto } from "./send";
import { serverRefreshPrList } from "./server-client";
import { isIceboxed, isRemoving, readState, type State, type WatchEntry, withState } from "./state";
import { openTab, TabFocus } from "./tab";
import { claimedCache, gitClean, type TopCache } from "./top";
import { errorMessage, log } from "./util";
import { enrollEntry, idleExpired, isResting, markFired, promptFor, shouldWatch, triggersFor, watchedClaim, watchKey } from "./watch";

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
  agent: (ws: string) => { state: AgentState | undefined; atMs: number | undefined };
  /** No uncommitted, stashed or unpushed work. */
  clean: (ws: string) => boolean;
  cache: (ws: string) => Pick<TopCache, "prsOpen" | "merged" | "title">;
  slug: (repo: string) => string | undefined;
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

/** Watch every workspace that has just finished with its PR open. */
function enroll(deps: WatchDeps, state: State, report: WatchReport) {
  const now = deps.now();

  Object.entries(state.workspaces).forEach(([ws, w]) => {
    const claim = watchedClaim(w);

    if (!claim || isOrchestrationTab(ws) || isRemoving(w) || isIceboxed(w)) {
      return;
    }

    const agent = deps.agent(ws);
    const cache = deps.cache(ws);
    const slug = deps.slug(claim.repo);

    if (!slug || !shouldWatch({ state: agent.state, prOpen: cache.prsOpen === true && !cache.merged, clean: () => deps.clean(ws) })) {
      return;
    }

    const key = watchKey(slug, claim.pr);
    const old = state.watching?.[key];
    const stoppedAt = iso(agent.atMs ?? now);

    if (old && old.ws === ws && old.noticedAt >= stoppedAt) {
      return;
    }

    const fresh: Omit<WatchEntry, "since" | "noticedAt"> = { ...claim, slug, ws };

    if (cache.title) fresh.title = cache.title;

    if (w.agent) fresh.agent = w.agent;

    if (w.launch) fresh.launch = w.launch;
    deps.update((s) => {
      s.watching = { ...s.watching, [key]: enrollEntry(s.watching?.[key], fresh, iso(now), stoppedAt) };
    });
    report.enrolled.push(key);
  });
}

/** The entries whose workspace still holds the watched branch, with that workspace. */
const liveEntries = (state: State): WatchEntry[] => Object.values(state.watching ?? {}).filter((e) => state.workspaces[e.ws]?.repos[e.repo]?.branch === e.branch);

/** Remove each watched workspace that has idled past `watch.idle-minutes` with nothing unsaved, unless it is in view. */
function reap(deps: WatchDeps, state: State, config: WatchConfig, report: WatchReport) {
  liveEntries(state).forEach((e) => {
    const w = state.workspaces[e.ws];

    if (!w || isRemoving(w) || deps.focused() === e.ws) {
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

    if (w && w.repos[entry.repo]?.branch !== entry.branch) {
      return drop(deps, key, report);
    }

    if (!read) {
      return;
    }

    const row = read.rows.find((r) => r.repo.toLowerCase() === entry.slug.toLowerCase() && r.number === entry.pr);

    if (!row) {
      return read.complete && read.covers(entry.slug) ? drop(deps, key, report) : undefined;
    }

    const triggers = triggersFor(entry, row, config.bots);

    // a workspace being removed comes back on the next tick; a running or asking agent finishes first
    if (!triggers.length || (w && (isRemoving(w) || !isResting(deps.agent(entry.ws).state)))) {
      return;
    }

    const prompt = promptFor(triggers, row.url);
    const nowIso = iso(deps.now());
    deps.update((s) => {
      const current = s.watching?.[key];

      if (current) s.watching = { ...s.watching, [key]: markFired(current, triggers, nowIso) };
    });

    let outcome: string;

    try {
      outcome = deps.deliver(entry, prompt);
    } catch (e) {
      outcome = `failed: ${errorMessage(e)}`;
    }

    deps.log(`${key}: ${outcome}`);
    report.fired.push({ key, prompt, outcome });
  });
}

function drop(deps: WatchDeps, key: string, report: WatchReport) {
  deps.update((s) => {
    const { [key]: _gone, ...rest } = s.watching ?? {};
    s.watching = rest;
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

  enroll(deps, deps.state(), report);
  reap(deps, deps.state(), config, report);
  fire(deps, deps.state(), config, report);

  return report;
}

/** The @prs list when young enough to act on. A list as long as the page size may be cut off, so it never proves a PR closed. */
export function freshRows(now: number, orgs: readonly string[]): WatchRows | undefined {
  const cache = readPrList("prs");

  if (cache.error || !cache.at || now - cache.at > WATCH_ROWS_MAX_AGE_MS) {
    return undefined;
  }

  const owners = new Set(orgs.map((o) => o.toLowerCase()));

  return { rows: cache.rows, complete: cache.rows.length < MAX_PAGE_SIZE, covers: (slug) => !owners.size || owners.has(slug.split("/")[0]!.toLowerCase()) };
}

/**
 * Hand `prompt` to `entry`'s workspace: type it into a running agent, reopen a closed agent pane or tab on the last
 * conversation, or recreate a removed workspace under the same name on the PR's branch and start it with `--continue`.
 */
export function deliver(entry: WatchEntry, prompt: string, mux: Mux = defaultMux()): string {
  const w = readState().workspaces[entry.ws];

  if (!w) {
    respawn(entry);
    openTab(entry.ws, prompt, TabFocus.Background, mux, true);

    return `recreated ${entry.ws} on ${entry.branch}`;
  }

  if (!mux.tabs().includes(entry.ws)) {
    openTab(entry.ws, prompt, TabFocus.Background, mux, true);

    return `reopened ${entry.ws}'s tab`;
  }

  if (findPane(mux.listPanes(), entry.ws, "claude")) {
    typeInto(entry.ws, prompt.replace(/[\x00-\x1f\x7f]+/g, " "), mux);

    return `sent the task to ${agentOf(w)} in ${entry.ws}`;
  }

  if (!ensureAgentPane(entry.ws, { mux }, prompt, Conversation.Continue)) {
    throw new Error(`${entry.ws} has a tab but its agent pane did not open`);
  }

  return `reopened ${entry.ws}'s agent`;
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
  agent: (ws) => ({ state: readAgentDetail(ws)?.state, atMs: readAgentAt(ws) }),
  clean: gitClean,
  cache: (ws) => claimedCache(ws),
  slug: slugOf,
  focused: () => (mux.inSession() ? mux.currentTab() : undefined),
  remove: (ws) => beginRemoval(ws, { landing: Landing.IfFocused, cause: CleanupCause.Watching }),
  deliver: (entry, prompt) => deliver(entry, prompt, mux),
  update: (fn) => withState(fn),
  now: Date.now,
  log,
});

/** `overbridge watch tick`: refresh the @prs list (through the server when it answers), then run one tick. */
export async function runWatchTick(): Promise<WatchReport> {
  const deps = defaultWatchDeps();

  if (!deps.config().enabled) {
    return { enrolled: [], removed: [], fired: [], dropped: [] };
  }

  try {
    const served = await serverRefreshPrList("prs");

    if (!served) refreshPrList("prs");
  } catch (e) {
    log(`watch: @prs refresh failed: ${errorMessage(e)}`);
  }

  return watchTick(deps);
}
