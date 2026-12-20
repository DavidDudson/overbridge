import { join } from "node:path";
import { reportError } from "./engine-error";
import { Conversation, ensureAgentPane } from "./agent-keep";
import { agentOf } from "./state";
import { readAgentDetail, type AgentState } from "./agent-state";
import { checkout, createWorkspace, removeWorkspace } from "./commands";
import { pidAlive } from "./proc";
import { defaultMux, type Mux } from "./mux";
import { findPane } from "./panes";
import { defaultReviewDeps, reviewTick } from "./review-env";
import { refreshPrList } from "./prlist-refresh";
import type { PrRow } from "./pr-rows";
import { scaffold } from "./scaffold";
import { typeInto } from "./send";
import { digestOf } from "./watch-digest";
import { contextDir, readStored } from "./pr-context-run";
import { bundleFile, type PrContext } from "./pr-context";
import { serverRefreshPrList } from "./server-client";
import { isIceboxed, isRemoving, readState, type State, type WatchEntry, withState, type WorkspaceState } from "./state";
import { openTab, TabFocus } from "./tab";
import { errorMessage, log } from "./util";
import { metaDir } from "./paths";
import {
  findWatchKey,
  holdsWatchedBranch,
  isResting,
  manualTriggers,
  markFired,
  promptFor,
  wantsOf,
  watchKey,
  type LayersOf,
  type TaskLayer,
  type Trigger,
  type WatchRow,
} from "./watch";

/** What a wake reads and does; tests fake every part. */
export interface WakeDeps {
  state: () => State;
  /** The agent's state, when its hook last recorded anything. */
  agent: (ws: string) => { state: AgentState | undefined };
  /** The branches of the multi-layer stack `branch` sits in, or none. */
  layers?: LayersOf;
  /** The held context bundle of `slug#pr` and the file it is in: a cache read, never a GitHub call. Absent: no digest. */
  context?: (slug: string, pr: number) => { bundle: PrContext; file: string } | undefined;
  /** Hand `prompt` to `entry`'s workspace: type it, reopen its agent, or recreate the workspace. Returns what it did. */
  deliver: (entry: WatchEntry, prompt: string) => string;
  update: (fn: (s: State) => void) => void;
  now: () => number;
}

/**
 * The task for `triggers` on `slug#pr`, with a digest of the held context bundle when it is of the head the trigger fired on
 * and was read since the PR last changed (an older one would describe threads and failures that no longer apply). No bundle, or a failed read, sends the plain task.
 */
interface TaskInput {
  triggers: readonly Trigger[];
  slug: string;
  pr: number;
  row: Partial<WatchRow> & Pick<WatchRow, "url">;
  layer?: TaskLayer;
}

function taskFor(deps: Pick<WakeDeps, "context" | "now">, task: TaskInput): string {
  const { triggers, slug, pr, row, layer } = task;
  let digest: string | undefined;

  try {
    const held = row.head === undefined ? undefined : deps.context?.(slug, pr);

    // the PR's own update time moves on every comment, review and push, so a bundle older than the row predates what fired
    if (held && held.bundle.headSha === row.head && (row.updatedAt === undefined || held.bundle.updatedAt >= row.updatedAt)) digest = digestOf({ ...held, ageMs: Math.max(0, deps.now() - held.bundle.builtAt) }, wantsOf(triggers));
  } catch {
    digest = undefined;
  }

  return promptFor(triggers, row.url, digest, layer);
}

/** The layer `entry` names when its workspace claims another layer of the stack, so the task says where to move. */
function layerOf(state: Pick<State, "workspaces">, entry: WatchEntry): TaskLayer | undefined {
  const claimed = state.workspaces[entry.ws]?.repos[entry.repo]?.branch;

  return claimed !== undefined && claimed !== entry.branch ? { repo: entry.repo, branch: entry.branch } : undefined;
}

const iso = (ms: number) => new Date(ms).toISOString();

/** Send `slug#pr`'s watched workspace its task now and mark the triggers fired, so the next tick does not repeat them; throws when it cannot. */
export function wakeWatched(deps: WakeDeps, slug: string, pr: number, row: WatchRow & Pick<PrRow, "url">): string {
  const state = deps.state();
  const key = findWatchKey(state.watching, slug, pr);
  const entry = key ? state.watching?.[key] : undefined;

  if (!key || !entry) {
    throw new Error(`${watchKey(slug, pr)} is not watched, so it has no workspace to wake`);
  }

  const w = state.workspaces[entry.ws];

  if (w) {
    refuseWake(entry, w, state, deps.agent(entry.ws).state, deps.layers);
  }

  const triggers = manualTriggers(row);
  const outcome = deps.deliver(entry, taskFor(deps, { triggers, slug, pr, row, layer: layerOf(state, entry) }));
  const nowIso = iso(deps.now());
  deps.update((s) => {
    const current = s.watching?.[key];

    if (current) s.watching = { ...s.watching, [key]: markFired(current, triggers, nowIso) };
  });

  return `${key}: ${outcome}`;
}

/** Throw why `entry`'s live workspace `w` cannot take a wake now. */
function refuseWake(entry: WatchEntry, w: WorkspaceState, state: State, agent: AgentState | undefined, layers?: LayersOf) {
  if (w.review) {
    throw new Error(`${entry.ws} is a review environment; the watch never sends it tasks`);
  }

  if (isIceboxed(w)) {
    throw new Error(`${entry.ws} is iceboxed; thaw it first`);
  }

  if (isRemoving(w)) {
    throw new Error(`${entry.ws} is being removed; wake it again once it is gone, and the watch recreates it`);
  }

  if (!holdsWatchedBranch(state, entry, layers)) {
    throw new Error(`${entry.ws} moved off ${entry.branch}; the next watch tick stops watching this PR`);
  }

  if (!isResting(agent)) {
    throw new Error(`${entry.ws}'s agent is ${agent ?? "in an unknown state"}; wake it once it stops`);
  }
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

  if (!readState().workspaces[entry.ws]) {
    respawn(entry);
    openOrThrow(entry.ws, prompt, mux);

    return `recreated ${entry.ws} on ${entry.branch}`;
  }

  return deliverTo(entry.ws, prompt, mux);
}

export function deliverTo(ws: string, prompt: string, mux: Mux = defaultMux()): string {
  if (!mux.inSession()) {
    throw new Error(`no tmux session to open ${ws} in`);
  }

  const w = readState().workspaces[ws];

  if (!w) {
    throw new Error(`${ws} is not a workspace`);
  }

  if (!mux.tabs().includes(ws)) {
    openOrThrow(ws, prompt, mux);

    return `reopened ${ws}'s tab`;
  }

  if (findPane(mux.listPanes(), ws, "claude")) {
    typeInto(ws, prompt, mux);

    return `sent the task to ${agentOf(w)} in ${ws}`;
  }

  if (!ensureAgentPane(ws, { mux }, prompt, Conversation.Continue)) {
    throw new Error(`${ws} has a tab but its agent pane did not open`);
  }

  return `reopened ${ws}'s agent`;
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

export const defaultWakeDeps = (mux: Mux = defaultMux()): WakeDeps => ({
  state: readState,
  agent: (ws) => ({ state: readAgentDetail(ws)?.state }),
  context: (slug, pr) => {
    const bundle = readStored(metaDir(), slug, pr);

    return bundle ? { bundle, file: join(contextDir(metaDir()), bundleFile(slug, pr)) } : undefined;
  },
  deliver: (entry, prompt) => sendWatchTask(entry, prompt, mux),
  update: (fn) => withState(fn),
  now: Date.now,
});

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

/** Refresh the reviews list (through the server when it answers), then open, re-prepare and finish review environments. A failure is logged, never thrown: the watch's own tick has already run. */
export async function runReviewTick(): Promise<void> {
  try {
    const served = await serverRefreshPrList("reviews");

    if (!served) {
      await refreshPrList("reviews");
    }

    const r = reviewTick(defaultReviewDeps());
    log(`review: opened ${r.opened.length}, refreshed ${r.refreshed.length}, removed ${r.removed.length}, failed ${r.failed.length}`);
  } catch (e) {
    log(`review: tick failed: ${errorMessage(e)}`);
    reportError("watch", e, { what: "review tick" });
  }
}
