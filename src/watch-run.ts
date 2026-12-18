import { isOlder } from "./stamp";
import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import { isAdmin } from "./admin";
import { reportError } from "./engine-error";
import { join } from "node:path";
import { openProposals } from "./change-proposal-store";
import { metaDir } from "./paths";
import { Conversation, ensureAgentPane } from "./agent-keep";
import { agentOf, claimOwner } from "./state";
import { readAgentDetail, readAgentAt, type AgentState } from "./agent-state";
import { CleanupCause } from "./cleanup-log";
import { checkout, createWorkspace, holdings, removeWorkspace } from "./commands";
import { getRepo, repoBySlug } from "./config";
import { pidAlive } from "./proc";
import { defaultMux, type Mux } from "./mux";
import { isOrchestrationTab } from "./orchestration";
import { findPane, hasAgentPane } from "./panes";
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
import { type Cover, cover, localStacks, type Stack, stackBranches, stackOf } from "./stack";
import { typeInto } from "./send";
import { emptyNudgeReport, type NudgeDeps, type NudgeReport, nudgeTick } from "./nudge-run";
import { readMainRed } from "./main-red";
import { draftHoldOf, mainBreakOf } from "./ci-hold";
import type { MainBreak } from "./nudge";
import { thaw } from "./icebox";
import { runLocalReviewTick } from "./local-review-tick";
import { digestOf } from "./watch-digest";
import { pendingCount } from "./check-wake";
import { readWake } from "./check-wake-store";
import { contextDir, readStored } from "./pr-context-run";
import { bundleFile, type PrContext } from "./pr-context";
import { run } from "./util";
import { serverRefreshPrList } from "./server-client";
import { type Claim, isIceboxed, isRemoving, readState, type State, type WatchEntry, withState, type WorkspaceState } from "./state";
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
  rearmFired,
  matchWatchKey,
  markFired,
  promptFor,
  retryHeld,
  wantsOf,
  shouldWatch,
  stoppedSinceWatch,
  type TriggerGate,
  triggersFor,
  unwatch,
  WATCH_RETRY_MS,
  watchedClaims,
  watchKey,
  type LayersOf,
  type TaskLayer,
  type Trigger,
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
export interface WatchDeps extends Partial<Pick<NudgeDeps, "stackLayers" | "mainRed" | "nudge" | "thaw">> {
  config: () => WatchConfig;
  waitsOnChecks?: (ws: string) => boolean;
  state: () => State;
  /** The @prs list, or undefined when it is too old or failed: no trigger fires and no entry is dropped then. */
  rows: () => WatchRows | undefined;
  /** The agent's state, when its hook last recorded anything, and when its last turn started (ms). */
  agent: (ws: string) => { state: AgentState | undefined; atMs: number | undefined; turnStartMs?: number | undefined };
  /** No uncommitted, stashed or unpushed work. */
  clean: (ws: string) => boolean;
  cache: (ws: string) => Pick<TopCache, "prsOpen" | "merged" | "title">;
  slug: (repo: string) => string | undefined;
  /** The branches of the multi-layer stack `branch` sits in, or none: every layer's PR belongs to the workspace claiming any layer. */
  layers: LayersOf;
  /** The registered repo name for a GitHub `owner/name`: a PR with no workspace can only be watched when its repo is registered. */
  repoOf: (slug: string) => string | undefined;
  /** The tab in view: never removed under the user. */
  focused: () => string | undefined;
  /** Whether `ws` has its agent pane open; absent means yes. */
  hasAgentPane?: (ws: string) => boolean;
  remove: (ws: string) => string | undefined;
  /** The held context bundle of `slug#pr` and the file it is in: a cache read, never a GitHub call. Absent: no digest. */
  context?: (slug: string, pr: number) => { bundle: PrContext; file: string } | undefined;
  /** Hand `prompt` to `entry`'s workspace: type it, reopen its agent, or recreate the workspace. Returns what it did. */
  deliver: (entry: WatchEntry, prompt: string) => string;
  holder?: (repo: string, branch: string, pr: number) => string | undefined;
  update: (fn: (s: State) => void) => void;
  now: () => number;
  log: (line: string) => void;
  openProposals: (ws: string) => number;
}

/** What a tick did, for `overbridge watch tick` to print and tests to read. */
export interface WatchReport extends NudgeReport {
  enrolled: string[];
  removed: string[];
  fired: { key: string; prompt: string; outcome: string }[];
  dropped: string[];
  /** Open PRs on the @prs list the watch does not hold, each with why (paused, opted out, stack, repo not registered). */
  notWatched: { key: string; reason: string }[];
  /** Why the tick could read no PR state: the @prs list was too old or failed to refresh, so nothing was enrolled or fired. */
  error?: string;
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

function taskFor(deps: Pick<WatchDeps, "context" | "now">, task: TaskInput): string {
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

const emptyReport = (): WatchReport => ({ enrolled: [], removed: [], fired: [], dropped: [], notWatched: [], ...emptyNudgeReport() });

/** How long after a fire a missing agent pane still counts as starting. */
export const AGENT_START_GRACE_MS = 5 * 60_000;

/** Most workspaces a tick recreates for PRs that have none, so a first start with many conflicting PRs does not open them all at once. */
export const MAX_RESPAWNS_PER_TICK = 2;

/** The name of the workspace the watch creates for a PR no workspace holds. */
export const watchWorkspaceName = (repo: string, pr: number): string => `watch-${repo}-${pr}`;

const iso = (ms: number) => new Date(ms).toISOString();

/**
 * Watch every claimed PR of each workspace that has finished with its PRs open since the watch first ran. Only a PR on the
 * @prs list is taken: that list holds only your own PRs, so a PR someone else opened is never watched.
 */
function enroll(deps: WatchDeps, state: State, read: WatchRows, report: WatchReport) {
  const ctx: EnrollCtx = { deps, state, read, report };

  Object.entries(state.workspaces).forEach(([ws, w]) => {
    if (w.review || isAdmin(w) || isOrchestrationTab(ws) || isRemoving(w) || isIceboxed(w)) {
      return;
    }

    watchedClaims(w).forEach((claim) => enrollClaim(ctx, ws, w, claim));
  });
}

interface EnrollCtx {
  deps: WatchDeps;
  state: State;
  read: WatchRows;
  report: WatchReport;
}

/** Whether `old` already watches from this turn, so no git read is needed. */
const watchedFromTurn = (old: WatchEntry | undefined, ws: string, readFrom: string): boolean => !!old && old.ws === ws && (old.noticedAt >= readFrom || (old.turnStartedAt ?? "") >= readFrom);

function freshEntryOf(claim: { repo: string; branch: string; pr: number }, slug: string, ws: string, w: WorkspaceState, title: string | undefined): Omit<WatchEntry, "since" | "noticedAt"> {
  const fresh: Omit<WatchEntry, "since" | "noticedAt"> = { ...claim, slug, ws };

  if (title) fresh.title = title;

  // the resolved kind, so a later change to the root default never respawns this conversation in another agent
  fresh.agent = agentOf(w);

  if (w.launch) fresh.launch = w.launch;

  return fresh;
}

function enrollClaim(ctx: EnrollCtx, ws: string, w: WorkspaceState, claim: { repo: string; branch: string; pr: number }) {
  const { deps, state, read, report } = ctx;
  const now = deps.now();
  const agent = deps.agent(ws);
  const slug = deps.slug(claim.repo);

  if (!slug || !stoppedSinceWatch(agent.atMs, state.watchSince) || !rowOf(read, { slug, pr: claim.pr })) {
    return;
  }

  // an entry stored under another spelling of the owner is the same PR: read and write it under that key
  const key = findWatchKey(state.watching, slug, claim.pr) ?? watchKey(slug, claim.pr);
  const old = state.watching?.[key];

  if (matchWatchKey(state.unwatched ?? [], slug, claim.pr) || (old && isPaused(old))) {
    return;
  }

  const readFrom = iso(agent.turnStartMs ?? agent.atMs ?? now);

  if (watchedFromTurn(old, ws, readFrom)) {
    return;
  }

  const cache = deps.cache(ws);

  if (!shouldWatch({ state: agent.state, prOpen: cache.prsOpen === true && !cache.merged, clean: () => deps.clean(ws) })) {
    return;
  }

  const fresh = freshEntryOf(claim, slug, ws, w, cache.title);
  deps.update((s) => {
    s.watching = { ...s.watching, [key]: enrollEntry(s.watching?.[key], fresh, iso(now), readFrom) };
  });
  report.enrolled.push(key);
}

/** The workspace and claim holding `slug#pr`, any layer of any claim; the watch delivers to it. */
function claimOf(deps: WatchDeps, state: State, slug: string, pr: number, branch?: string): { ws: string; w: WorkspaceState; repo: string; branch: string } | undefined {
  for (const [ws, w] of Object.entries(state.workspaces)) {
    // a workspace being removed still holds the branch until it is gone: fire waits for it, so no second one is made
    if (w.review || isOrchestrationTab(ws)) continue;

    for (const [repo, c] of Object.entries(w.repos)) {
      const holds = c.pr === pr || (branch !== undefined && c.branch !== undefined && (c.branch === branch || deps.layers(repo, c.branch).includes(branch)));

      if (holds && c.branch && deps.slug(repo)?.toLowerCase() === slug.toLowerCase()) return { ws, w, repo, branch: c.branch };
    }
  }

  return undefined;
}

const holdsEntry = (deps: WatchDeps, state: State, entry: WatchEntry): boolean =>
  holdsWatchedBranch(state, entry, deps.layers) || deps.holder?.(entry.repo, entry.branch, entry.pr) === entry.ws;

type ListedBase = Pick<WatchEntry, "slug" | "pr" | "title" | "since" | "noticedAt" | "seen" | "listed">;

/** A stack layer's PR keeps its own branch, so its entry follows that layer while the claim moves between layers. */
function claimedListedEntry(base: ListedBase, row: PrRow, claim: NonNullable<ReturnType<typeof claimOf>>): WatchEntry {
  const entry: WatchEntry = { ...base, repo: claim.repo, branch: row.branch ?? claim.branch, ws: claim.ws, agent: agentOf(claim.w) };

  if (claim.w.launch) entry.launch = claim.w.launch;

  return entry;
}

/** The entry for a listed PR no workspace claims, or why it cannot be held. */
function unclaimedListedEntry(deps: WatchDeps, state: State, base: ListedBase, row: PrRow): { entry: WatchEntry } | { why: string } {
  const repo = deps.repoOf(row.repo);

  if (!repo) return { why: `${row.repo} is not registered (overbridge repo add), so no workspace can be made for it` };

  if (!row.branch) return { why: "its head branch is not on the list yet; the next refresh reads it" };
  const owner = deps.holder?.(repo, row.branch, row.number);
  const held = owner === undefined ? undefined : state.workspaces[owner];
  const entry: WatchEntry = held && owner ? { ...base, repo, branch: row.branch, ws: owner, agent: agentOf(held) } : { ...base, repo, branch: row.branch, ws: watchWorkspaceName(repo, row.number) };

  if (held?.launch) entry.launch = held.launch;

  return { entry };
}

/** Watch every open PR on the @prs list that no entry holds, whatever its workspace does or its silence; a PR it cannot hold goes in the report with why. */
function enrollListed(deps: WatchDeps, state: State, read: WatchRows, report: WatchReport) {
  const nowIso = iso(deps.now());

  read.rows
    .filter((r) => !r.merged)
    .forEach((row) => {
      const key = findWatchKey(state.watching, row.repo, row.number) ?? watchKey(row.repo, row.number);
      const held = state.watching?.[key];
      const skip = (reason: string) => void report.notWatched.push({ key, reason });

      if (held) return isPaused(held) ? skip("paused from @prs (w resumes it)") : undefined;

      if (matchWatchKey(state.unwatched ?? [], row.repo, row.number)) return skip("stopped with watch rm (watch toggle resumes it)");

      const claim = claimOf(deps, state, row.repo, row.number, row.branch);
      const base = { slug: row.repo, pr: row.number, title: row.title, since: nowIso, noticedAt: nowIso, seen: true, listed: true } as const;
      const made = claim ? { entry: claimedListedEntry(base, row, claim) } : unclaimedListedEntry(deps, state, base, row);

      if ("why" in made) return skip(made.why);
      const { entry } = made;

      deps.update((s) => {
        s.watching = { ...s.watching, [key]: entry };
      });
      report.enrolled.push(key);
    });
}

/** A workspace the watch may act on: there, not being removed and not iceboxed (thaw brings that one back). */
export const actionable = (w: WorkspaceState | undefined): w is WorkspaceState => w !== undefined && !w.review && !isRemoving(w) && !isIceboxed(w);

/** The open row of `entry`'s PR in `read`, matched without case. */
const rowOf = (read: WatchRows | undefined, entry: Pick<WatchEntry, "slug" | "pr">): PrRow | undefined =>
  read?.rows.find((r) => r.repo.toLowerCase() === entry.slug.toLowerCase() && r.number === entry.pr);

/** Whether `entry`'s PR has a trigger waiting on this tick's rows that the watch can still deliver. */
function hasPending(entry: WatchEntry, read: WatchRows | undefined, config: WatchConfig, gateOf: GateOf): boolean {
  if (entry.failure !== undefined) {
    return false;
  }

  const row = rowOf(read, entry);

  return row !== undefined && triggersFor({ ...entry, fired: rearmFired(entry.fired, row) }, row, config.bots, gateOf(row)).length > 0;
}

/** The trigger gate of one row on this tick. */
type GateOf = (row: PrRow) => TriggerGate;

/** One tick's gates, and the default branches' red checks they were built from. */
interface TickGates {
  gateOf: GateOf;
  mainRed: Map<string, MainBreak>;
}

/** The default branches' red checks for this tick's failing PRs (read once, shared with the nudges), and each row's trigger gate. */
function tickGates(deps: WatchDeps, read: WatchRows | undefined, config: WatchConfig): TickGates {
  const slugs = [...new Set((read?.rows ?? []).filter((r) => r.ci === "failure" && r.failing?.length).map((r) => r.repo))];
  const mainRed = slugs.length ? (deps.mainRed?.(slugs) ?? new Map<string, MainBreak>()) : new Map<string, MainBreak>();
  const now = deps.now();
  const mainFailingOf = (slug: string) => (config.skipMainRed ? (mainBreakOf(mainRed, slug)?.failing ?? []) : []);

  return { mainRed, gateOf: (row) => ({ draft: draftHoldOf(row, now, config.draftHoldHours), mainFailing: mainFailingOf(row.repo) }) };
}

/** What one tick's reap and fire passes share. */
interface TickCtx {
  deps: WatchDeps;
  state: State;
  config: WatchConfig;
  report: WatchReport;
  read: WatchRows | undefined;
  gateOf: GateOf;
}

/**
 * Remove each watched workspace that has idled past `watch.idle-minutes` with nothing unsaved, unless it is in view or any of
 * its PRs (a stack's layers, several claims) is paused, listed or has a trigger waiting. Each workspace is removed once.
 */
function reap(ctx: TickCtx) {
  const { deps, state, config, report, read, gateOf } = ctx;
  const held = Object.values(state.watching ?? {}).filter((e) => holdsEntry(deps, state, e));
  const byWorkspace = Map.groupBy(held, (e) => e.ws);

  byWorkspace.forEach((entries, ws) => {
    const w = state.workspaces[ws];

    // a trigger waiting on this tick goes to the workspace as it is, so removing it first would only make fire recreate it
    if (!actionable(w) || deps.focused() === ws || deps.waitsOnChecks?.(ws) || entries.some((e) => isPaused(e) || e.listed || hasPending(e, read, config, gateOf))) {
      return;
    }

    const agent = deps.agent(ws);

    if (!idleExpired(agent.state, agent.atMs, deps.now(), config.idleMinutes) || deps.openProposals(ws) > 0 || !deps.clean(ws)) {
      return;
    }

    const refusal = deps.remove(ws);
    deps.log(refusal ?? `removing ${ws}: watched and idle for ${config.idleMinutes}m`);

    if (!refusal) report.removed.push(ws);
  });
}

/** What one fire pass has done so far. */
interface FireRun {
  respawns: number;
  messaged: Set<string>;
}

const settleEntry = (deps: WatchDeps, key: string, next: (current: WatchEntry) => WatchEntry) =>
  deps.update((s) => {
    const current = s.watching?.[key];

    if (current) s.watching = { ...s.watching, [key]: next(current) };
  });

/** The open row of an entry that may fire, after dropping a gone one and noting it seen and rearmed; undefined when the entry has nothing to do this tick. */
function firableRow(ctx: TickCtx, key: string, entry: WatchEntry, w: WorkspaceState | undefined): PrRow | undefined {
  const { deps, state, report, read } = ctx;

  if (w && !holdsEntry(deps, state, entry)) {
    drop(deps, key, report);

    return undefined;
  }

  if (!read) {
    return undefined;
  }

  const row = rowOf(read, entry);

  // a PR the list never showed (not yours, or another org) cannot be read from it, so only a PR it listed before counts as gone
  if (!row) {
    if (entry.seen && read.complete && read.covers(entry.slug)) drop(deps, key, report);

    return undefined;
  }

  if (!entry.seen) settleEntry(deps, key, (current) => ({ ...current, seen: true }));

  if (isPaused(entry)) {
    return undefined;
  }

  if (rearmFired(entry.fired, row) !== entry.fired) settleEntry(deps, key, (current) => ({ ...current, fired: rearmFired(current.fired, row) ?? {} }));

  return row;
}

/** Whether a workspace's agent is still working, so the task waits: an iceboxed or departing workspace waits, and a running or asking agent finishes first; one with no agent pane has nothing to finish. */
function agentBusy(deps: WatchDeps, entry: WatchEntry, w: WorkspaceState | undefined, now: number): boolean {
  if (!w) return false;

  if (!actionable(w)) return true;

  // a pane the last fire opened may not be titled yet, so it counts as open until AGENT_START_GRACE_MS has passed
  const justFired = entry.firedAt !== undefined && now - Date.parse(entry.firedAt) < AGENT_START_GRACE_MS;
  const paneOpen = justFired || (deps.hasAgentPane?.(entry.ws) ?? true);

  return paneOpen && !isResting(deps.agent(entry.ws).state);
}

/** Send `entry`'s task, recording the fire or the failure; returns the outcome line. */
function deliverTask(deps: WatchDeps, key: string, entry: WatchEntry, sent: { triggers: readonly Trigger[]; prompt: string; nowIso: string }): string {
  const { triggers, prompt, nowIso } = sent;

  try {
    const outcome = deps.deliver(entry, prompt);
    settleEntry(deps, key, (current) => markFired(current, triggers, nowIso));

    return outcome;
  } catch (e) {
    const failure = errorMessage(e);
    reportError("watch", e, { what: "deliver task", ws: entry.ws });
    settleEntry(deps, key, (current) => markFailed(current, failure, nowIso));

    return `failed: ${failure}; retrying after ${WATCH_RETRY_MS / 60_000}m`;
  }
}

function fireEntry(ctx: TickCtx, key: string, entry: WatchEntry, run: FireRun) {
  const { deps, state, config, report, gateOf } = ctx;
  const w = state.workspaces[entry.ws];
  const row = firableRow(ctx, key, entry, w);

  if (!row) {
    return;
  }

  const triggers = triggersFor({ ...entry, fired: rearmFired(entry.fired, row) }, row, config.bots, gateOf(row));
  const now = deps.now();

  // one task per workspace per tick: a second PR's triggers stay armed for the next tick, once the agent rests again
  if (!triggers.length || run.messaged.has(entry.ws) || retryHeld(entry, now) || agentBusy(deps, entry, w, now)) {
    return;
  }

  const owner = w ? undefined : deps.holder?.(entry.repo, entry.branch, entry.pr);

  // checkout refuses a PR another workspace holds, so recreating this one would fail on every retry
  if (owner) {
    const moved = state.workspaces[owner];
    settleEntry(deps, key, ({ failure: _failure, failedAt: _failedAt, ...rest }) => ({ ...rest, ws: owner, agent: agentOf(moved) }));

    return;
  }

  // creating a workspace is costly: the rest wait for the next tick
  if (!w && run.respawns >= MAX_RESPAWNS_PER_TICK) {
    return;
  }

  if (!w) run.respawns++;

  const prompt = taskFor(deps, { triggers, slug: entry.slug, pr: entry.pr, row, layer: layerOf(state, entry) });
  const outcome = deliverTask(deps, key, entry, { triggers, prompt, nowIso: iso(now) });

  deps.log(`${key}: ${outcome}`);
  report.fired.push({ key, prompt, outcome });
  run.messaged.add(entry.ws);
}

/** Fire each entry's triggers, and drop entries whose PR left the list (closed or merged) or whose workspace moved to another branch. */
function fire(ctx: TickCtx): Set<string> {
  const run: FireRun = { respawns: 0, messaged: new Set<string>() };

  Object.entries(ctx.state.watching ?? {}).forEach(([key, entry]) => fireEntry(ctx, key, entry, run));

  return run.messaged;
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
  const report = emptyReport();

  if (!config.enabled) {
    return report;
  }

  if (deps.state().watchSince === undefined) {
    const since = deps.now();
    deps.update((s) => {
      s.watchSince ??= since;
    });
  }

  const read = deps.rows();

  if (read) {
    enroll(deps, deps.state(), read, report);
    enrollListed(deps, deps.state(), read, report);
  } else {
    report.error = "the @prs list is older than 15 minutes or failed to refresh: nothing was read, so no PR was enrolled or checked";
  }

  const { gateOf, mainRed } = tickGates(deps, read, config);
  reap({ deps, state: deps.state(), config, report, read, gateOf });
  const messaged = fire({ deps, state: deps.state(), config, report, read, gateOf });

  if (read) {
    nudgeTick({ ...deps, nudge: deps.nudge, thaw: deps.thaw }, read, config, report, { sent: messaged, red: mainRed });
  }

  return report;
}

/** Send `slug#pr`'s watched workspace its task now and mark the triggers fired, so the next tick does not repeat them; throws when it cannot. */
export function wakeWatched(deps: Pick<WatchDeps, "state" | "agent" | "deliver" | "update" | "now" | "context"> & Partial<Pick<WatchDeps, "layers">>, slug: string, pr: number, row: WatchRow & Pick<PrRow, "url">): string {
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

/** The @prs list when young enough to act on. A list as long as the page size may be cut off, so it never proves a PR closed. */
export function freshRows(now: number, orgs: readonly string[]): WatchRows | undefined {
  const cache = readPrList("prs");

  if (cache.error || !cache.at || isOlder(cache.at, now, WATCH_ROWS_MAX_AGE_MS)) {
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

export const slugOf = (repo: string): string | undefined => {
  try {
    return ownerRepo(getRepo(repo).url);
  } catch {
    return undefined;
  }
};

export const holderOf = (state: State, repo: string, branch: string, pr: number, held: { stacks: Stack[]; coverOf: (ws: string, c: Claim) => Cover }): string | undefined =>
  claimOwner(state, repo, cover(held.stacks, [branch], [pr]), held.coverOf, "");

export const defaultWatchDeps = (mux: Mux = defaultMux()): WatchDeps => ({
  config: () => loadRootLayers().watch,
  state: readState,
  rows: () => freshRows(Date.now(), loadRootLayers().githubOrgs),
  agent: (ws) => ({ state: readAgentDetail(ws)?.state, atMs: readAgentAt(ws), turnStartMs: readTurn(ws)?.startedAt }),
  clean: gitClean,
  openProposals: (ws) => openProposals(metaDir(), ws),
  cache: (ws) => claimedCache(ws),
  slug: slugOf,
  layers: stackBranches,
  repoOf: repoBySlug,
  focused: () => (mux.inSession() ? mux.currentTab() : undefined),
  hasAgentPane: (ws) => hasAgentPane(ws, mux),
  remove: (ws) => beginRemoval(ws, { landing: Landing.IfFocused, cause: CleanupCause.Watching }),
  context: (slug, pr) => {
    const bundle = readStored(metaDir(), slug, pr);

    return bundle ? { bundle, file: join(contextDir(metaDir()), bundleFile(slug, pr)) } : undefined;
  },
  deliver: (entry, prompt) => sendWatchTask(entry, prompt, mux),
  holder: (repo, branch, pr) => {
    const stacks = localStacks(repo);

    return holderOf(readState(), repo, branch, pr, { stacks, coverOf: holdings(repo, stacks) });
  },
  stackLayers: (repo, branch) => {
    const s = stackOf(localStacks(repo), branch);

    return s && s.layers.length > 1 ? s.layers : undefined;
  },
  mainRed: (slugs) => readMainRed(slugs, run),
  nudge: (ws, prompt) => typeInto(ws, prompt, mux),
  thaw: (ws) => thaw(ws),
  // with the wake off nothing settles a stale entry, so it must not keep the workspace from being reaped
  waitsOnChecks: (ws) => loadRootLayers().checkWake.enabled && pendingCount(readWake(ws)) > 0,
  update: (fn) => withState(fn),
  now: Date.now,
  log,
});

/** `overbridge watch tick`: refresh the @prs list (through the server when it answers), then run one tick. */
export async function runWatchTick(): Promise<WatchReport> {
  const deps = defaultWatchDeps();
  const idle = emptyReport();

  const reviewsOn = loadRootLayers().reviewEnv.enabled;
  const wakesOn = loadRootLayers().checkWake.enabled;

  if (!takeWatchLock(process.pid)) {
    return idle;
  }

  try {
    try {
      await runLocalReviewTick();
    } catch (e) {
      reportError("watch", e, { what: "local review tick" });
    }

    // workspaces whose results were just typed in: their agent has not started its turn, so its idle record is still the old one
    const woken = new Set<string>();

    if (wakesOn) {
      try {
        const wake = await (await import("./check-wake-run")).runWakeTick();
        [...wake.delivered, ...wake.thawed].forEach((ws) => woken.add(ws));
      } catch (e) {
        reportError("watch", e, { what: "check wake tick" });
      }
    }

    if (!deps.config().enabled && !reviewsOn) {
      return idle;
    }

    const waits = deps.waitsOnChecks;
    const report = deps.config().enabled ? await refreshAndTick({ ...deps, waitsOnChecks: (ws) => woken.has(ws) || waits?.(ws) === true }) : idle;

    if (deps.config().enabled) {
      await (await import("./block-pr-run")).runPrBlockers();
    }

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

/** What the last tick left unwatched and why, for `overbridge watch ls`. */
export const watchStatusPath = () => join(metaDir(), "watch-status.json");

export interface WatchStatus {
  at: string;
  watched: number;
  notWatched: WatchReport["notWatched"];
  /** Workspaces that hold PRs another workspace holds as well. */
  duplicates?: WatchReport["duplicates"];
  error?: string;
}

/** Record the tick's gaps (atomic rename), so a PR left unwatched is visible, not silent. Best effort. */
function writeStatus(deps: WatchDeps, report: WatchReport) {
  try {
    const status: WatchStatus = { at: iso(deps.now()), watched: Object.keys(deps.state().watching ?? {}).length, notWatched: report.notWatched };

    if (report.error) status.error = report.error;

    if (report.duplicates.length) status.duplicates = report.duplicates;
    mkdirSync(metaDir(), { recursive: true });
    const tmp = `${watchStatusPath()}.${process.pid}.tmp`;
    writeFileSync(tmp, JSON.stringify(status, null, 2) + "\n");
    renameSync(tmp, watchStatusPath());

    if (report.error || report.notWatched.length) {
      deps.log(`watch: ${report.error ?? ""}${report.notWatched.map((n) => `${n.key}: ${n.reason}`).join("; ")}`);
    }
  } catch (e) {
    deps.log(`watch: could not write status: ${errorMessage(e)}`);
    reportError("watch", e, { what: "write status" });
  }
}

async function refreshAndTick(deps: WatchDeps): Promise<WatchReport> {
  try {
    const served = await serverRefreshPrList("prs");

    if (!served) {
      await refreshPrList("prs");
    }
  } catch (e) {
    log(`watch: @prs refresh failed: ${errorMessage(e)}`);
    reportError("watch", e, { what: "@prs refresh" });
  }

  const report = watchTick(deps);
  writeStatus(deps, report);

  return report;
}
