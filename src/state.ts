import { closeSync, mkdirSync, openSync, readFileSync, renameSync, rmSync, statSync, watch, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type AgentLaunch, launchFault } from "./agent-launch";
import { AgentKind, isAgentKind } from "./agent-kind";
import type { CleanupCause, CleanupRecord } from "./cleanup-log";
import { isJsonNumber } from "./json";
import type { NudgeRecord } from "./nudge";
import { metaDir } from "./paths";
import { pidAlive } from "./proc";
import { type Cover, overlaps } from "./stack";
import { describeValue, errorMessage, fail, isRecord, isString, type Json, type JsonObject } from "./util";

/** What a claim was moved from by a re-bind (`overbridge start` inside a task workspace, or `--here`). */
type ReboundFrom = { branch: string; pr?: number };

export type Claim = { branch?: string; pr?: number; reboundFrom?: ReboundFrom };

/** Branch prefix for a workspace started with no work item. */
const TASK_BRANCH_PREFIX = "task/";

/** A claim on a `task/` branch that has no PR yet: work with no item that can continue into one. */
export const isTaskClaim = (c: Claim): boolean => c.branch?.startsWith(TASK_BRANCH_PREFIX) === true && c.pr === undefined;

/** A background removal in flight: when it started, what started it and, once spawned, the worker's pid. */
export type Removing = { since: string; cause?: CleanupCause; pid?: number };

/** Why a workspace that would be removed by itself is kept; shown on its sidebar card. */
export const RemovalBlock = { MergedUnsaved: "merged-unsaved" } as const;

export type RemovalBlock = (typeof RemovalBlock)[keyof typeof RemovalBlock];

/** A repo whose worktree `icebox --drop-worktree` removed, and the branch it was on; `thaw` recreates it there. */
export type DroppedRepo = { repo: string; branch?: string };

/** Why a workspace is iceboxed: the user froze it, it waits on another workspace, or overbridge paused it (machine pressure). */
export const IceboxReason = { Frozen: "frozen", Blocked: "blocked", Paused: "paused", LocalReview: "local review", CheckWait: "check-wait" } as const;

export type IceboxReason = (typeof IceboxReason)[keyof typeof IceboxReason];

/** A paused workspace: no tab, no processes, claims kept. */
export type Iceboxed = { since: string; handoff?: string; dropped?: DroppedRepo[]; /** Unset on records from before reasons: read through `iceboxReason`. */ reason?: IceboxReason; blocked?: Blocked };

/** The reason `i` is iceboxed; an older record is blocked when it names a blocker, else frozen. */
export const iceboxReason = (i: Iceboxed): IceboxReason => i.reason ?? (i.blocked ? IceboxReason.Blocked : IceboxReason.Frozen);

/** The workspace (and its claim, as it was when the block was set) that another one waits on. */
type WorkspaceBlocker = { ws: string; repo?: string; branch?: string; pr?: number };

/** A PR that a workspace waits on, whoever opened it: `slug` is its `owner/name`. */
export type PrBlocker = { slug: string; pr: number };

export type Blocker = WorkspaceBlocker | PrBlocker;

const isPrBlocker = (b: Blocker): b is PrBlocker => !("ws" in b);

type BlockedBase = {
  /** Set once the blocker was removed without merging (ISO time and why): nothing revives the workspace; `thaw` or a new `block` does. */
  gone?: { at: string; why: string };
  /** A PR blocker's head that already had failed CI or a conflict when the block was set, so only a change wakes the workspace. */
  seen?: { ci?: string; conflict?: string };
};

/** Waits on another workspace: the merged-PR sweep thaws it when that one merges (`src/block.ts`). */
export type WorkspaceBlocked = BlockedBase & { on: WorkspaceBlocker };

/**
 * Waits on a PR: the watch thaws it when the PR merges, or its CI fails or it conflicts on a head `seen` does not hold
 * (`src/block-pr.ts`). Stored as `onPr`, never `on`, because a build that predates PR blocks reads `on.ws` and would mark it gone.
 */
export type PrBlocked = BlockedBase & { onPr: PrBlocker };

/** Why an iceboxed workspace is frozen. */
export type Blocked = WorkspaceBlocked | PrBlocked;

export const isPrBlocked = (b: Blocked): b is PrBlocked => "onPr" in b;

/** What `b` waits on. */
const waitsOn = (b: Blocked): Blocker => (isPrBlocked(b) ? b.onPr : b.on);

export const describeBlocker = (b: Blocker): string =>
  isPrBlocker(b) ? `${b.slug}#${b.pr}` : `${b.ws}${b.branch ? ` (${b.repo ? `${b.repo}:` : ""}${b.branch}${b.pr ? ` #${b.pr}` : ""})` : ""}`;

/** What a blocked workspace waits on, or that its blocker went without merging. */
export const blockedLabel = (b: Blocked): string =>
  b.gone ? `blocker ${isPrBlocked(b) ? `${describeBlocker(b.onPr)} closed` : `${b.on.ws} removed`}, not merged` : `blocked on ${describeBlocker(waitsOn(b))}`;

/** What to show for an iceboxed workspace: its block, or its plain reason (frozen, paused). */
export const iceboxLabel = (i: Iceboxed): string => (iceboxReason(i) === IceboxReason.Blocked && i.blocked ? blockedLabel(i.blocked) : iceboxReason(i));

/** Where a review environment is: prepared feedback is held until the user posts or dismisses it. */
export const ReviewStatus = { Queued: "queued", Preparing: "preparing", Ready: "ready", Approved: "approved", Posted: "posted" } as const;

export type ReviewStatus = (typeof ReviewStatus)[keyof typeof ReviewStatus];

/** A review environment (`src/review-env.ts`): a workspace opened to review someone else's PR. */
export type ReviewEnv = {
  /** The GitHub `owner/name` and number of the PR under review. */
  slug: string;
  pr: number;
  /** The PR head commit the held feedback was prepared for; a new head means re-prepare. */
  head?: string;
  status: ReviewStatus;
  /** When the environment was opened (ISO). */
  since: string;
};

/** An admin workspace (`src/admin.ts`): started by the user for home, nix-home and rule changes. */
type AdminMark = { since: string };

/**
 * The agent's recommendation to remove its workspace (`overbridge cleanup mark`, `release --cleanup`): it ended with no PR to ship.
 * `heads` is each repo's HEAD commit at the time; a later commit, push or PR makes the mark stale (`src/cleanup-mark.ts`).
 */
export type CleanupMark = {
  reason: string;
  /** Follow-up items the agent filed, for the report. */
  items?: string[];
  /** When it was marked (ISO). */
  at: string;
  heads: Record<string, string>;
};

export type RiskMark = {
  repo: string;
  file: string;
  lines?: [number, number];
  why: string;
};

type LocalReviewMark = {
  summary: string;
  at: string;
  heads: Record<string, string>;
  risks?: RiskMark[];
};

export type WorkspaceState = {
  created: string;
  localReview?: LocalReviewMark;
  /** Set by the agent when it finished with no PR; `overbridge cleanup` reads it, a commit, push or PR clears it. */
  cleanup?: CleanupMark;
  /** Set on an admin workspace: marked in the sidebar, stricter prompt and permissions, never reaped, swept or watched, and it cannot decide requests. */
  admin?: AdminMark;
  /** Set on a review environment; it gets its own sidebar section and is never swept, watched or cleaned up by the PR rules. */
  review?: ReviewEnv;
  repos: Record<string, Claim>;
  /** Set while the background removal worker runs; the sidebar hides the workspace meanwhile. */
  removing?: Removing;
  /** Why the last background removal failed; shown on the workspace's sidebar card. */
  removeError?: string;
  /** When `removeError` was recorded (ISO); unset on errors from older builds. */
  removeErrorAt?: string;
  /** How many removals of this workspace have failed so far; kept across retries so the sweep's wait grows, gone with the workspace. */
  removeFailures?: number;
  /** Set by the merged-PR sweep when the workspace would be removed but holds unsaved work. */
  removalBlocked?: RemovalBlock;
  /** Set by `overbridge icebox`; cleared by `thaw`. The workspace has no tab while it is set. */
  iceboxed?: Iceboxed;
  /** The agent the workspace runs; Claude when unset. Chosen when the workspace is created. */
  agent?: AgentKind;
  /** Set by `overbridge lsp enable`: the workspace opted in to language servers. */
  lsp?: true;
  /** Set by `overbridge relaunch`: env and args the agent starts with, over the root config's `agent-launch`. */
  launch?: AgentLaunch;
  /** Set by `overbridge start --zero-comments` (true) or `--no-zero-comments` (false): over the repo's `agent.zero-comments`. Unset follows the repo. */
  zeroComments?: boolean;
};

/** What a watched PR's triggers last fired for, so each fires once: the PR head commit for CI and conflicts. */
export type WatchFired = {
  ci?: string;
  conflict?: string;
  /** The count (as text) of open bot threads the feedback trigger last fired for; cleared once none are open. */
  threads?: string;
  /** The head whose CI trigger was re-armed once already, so CI flapping on one head fires at most twice. */
  ciRearmed?: string;
};

/**
 * A PR overbridge watches after its workspace finished (`src/watch.ts`). It outlives the workspace, which the watch removes
 * once idle and recreates under the same name, on the same branch, when a trigger fires.
 */
export type WatchEntry = {
  repo: string;
  /** The GitHub `owner/name` the PR is in, as the @prs list names it. */
  slug: string;
  branch: string;
  pr: number;
  /** The workspace that opened it, and the name a respawn recreates. */
  ws: string;
  title?: string;
  agent?: AgentKind;
  launch?: AgentLaunch;
  /** When the PR was first watched (ISO). */
  since: string;
  /** A bot review or comment after this (ISO) brings the workspace back: the agent's last stop, or the last trigger. */
  noticedAt: string;
  fired?: WatchFired;
  /** When a trigger last brought the workspace back or sent it a task (ISO). */
  firedAt?: string;
  /** What that trigger was, for the sidebar. */
  firedFor?: string;
  /** Whether that trigger sent the agent to `/resolve-feedback`. */
  feedbackFired?: boolean;
  /** The start of the agent turn this entry was last enrolled from (ISO); a held-back `noticedAt` would otherwise re-read git every tick. */
  turnStartedAt?: string;
  /** The @prs list has listed this PR, so its absence later means it closed or merged. */
  seen?: boolean;
  /** Why the last delivery failed, and when (ISO); the trigger is retried once `WATCH_RETRY_MS` has passed. */
  failure?: string;
  failedAt?: string;
  /** Enrolled from the @prs list, not from a finished workspace: the watch never removes its workspace as idle, since the agent may not have finished. */
  listed?: true;
  /** When the user paused watching from @prs (ISO): no trigger fires and the workspace is not removed while idle. */
  paused?: string;
};

export type State = {
  version: 1;
  workspaces: Record<string, WorkspaceState>;
  /** Watched PRs by `watchKey` (`owner/name#number`). */
  watching?: Record<string, WatchEntry>;
  /** When a sidebar last took the watch tick (ms), so only one sidebar runs it per interval. */
  watchAt?: number;
  /** The process running a watch tick, so two never overlap. */
  watchPid?: number;
  /** PRs (`watchKey`) the user stopped watching with `overbridge watch rm`; enrollment never adds them back until `watch toggle`. */
  unwatched?: string[];
  /** When the watch first ran (ms): only agents that stop after it are watched, so turning it on never sweeps old workspaces. */
  watchSince?: number;
  /** When a sidebar last took the merged-PR sweep (ms), so only one sidebar runs it per interval. */
  mergeSweepAt?: number;
  /** Review requests (`reviewKey`) the user dismissed; the review tick never opens an environment for them again. */
  reviewDismissed?: string[];
  /** Finished workspace removals, newest last, for the sidebar to list. */
  cleanups?: CleanupRecord[];
  /** The last nudge of each idle workspace's PR or stack, by `nudgeKey`: what `src/nudge.ts` decides from. */
  nudges?: Record<string, NudgeRecord>;
  /** The workspace routed to fix a main-wide CI break, by repo `owner/name`. */
  mainFix?: Record<string, string>;
};

const STATE_FILE = "state.json";
const statePath = () => join(metaDir(), STATE_FILE);
const lockPath = () => join(metaDir(), "state.lock");

const LOCK_WAIT_MS = 15_000;
const LOCK_STALE_MS = 60_000;

export function readState(): State {
  try {
    return JSON.parse(readFileSync(statePath(), "utf8"));
  } catch (e: any) {
    if (e.code === "ENOENT") return { version: 1, workspaces: {} };
    throw e;
  }
}

/** What `tryReadState` found: the state to use, and why the file could not be used when it fell back. */
export interface StateRead {
  state: State;
  fault?: string;
}

/** `readState` for a pane that must keep running: `fallback` plus why when the file is unreadable; writers keep `readState` so `withState` never overwrites a file it cannot parse. */
export function tryReadState(fallback: State = { version: 1, workspaces: {} }): StateRead {
  let state: State;

  try {
    state = readState();
  } catch (e) {
    return { state: fallback, fault: `${STATE_FILE}: ${errorMessage(e)}` };
  }

  if (!isRecord(state)) return { state: fallback, fault: `${STATE_FILE}: expected a mapping, got ${describeValue(state)}` };

  if (!isRecord(state.workspaces)) return { state: fallback, fault: `${STATE_FILE}: workspaces is ${describeValue(state.workspaces)}, not a mapping` };

  return { state };
}

/** Why one workspace record in state cannot be trusted (a hand edit, a half-written file), or undefined when its shape is right. */
const isLineRange = (v: Json): boolean => Array.isArray(v) && v.length === 2 && v.every((n) => isJsonNumber(n) && Number.isInteger(n) && n >= 1) && Number(v[0]) <= Number(v[1]);

const isRiskMark = (v: Json): boolean => isRecord(v) && isString(v.repo) && isString(v.file) && isString(v.why) && (v.lines === undefined || isLineRange(v.lines));

const isDateString = (v: Json | undefined): boolean => isString(v) && !Number.isNaN(Date.parse(v));

/** Why the removal fields of a workspace record are wrong, or undefined. */
function removalFault(w: JsonObject): string | undefined {
  if (w.removing !== undefined) {
    if (!isRecord(w.removing)) return `state record has removing as ${describeValue(w.removing)}`;

    if (!isDateString(w.removing.since)) return "state record's removing has no valid since";
  }

  if (w.removeError !== undefined && !isString(w.removeError)) return `state record has removeError as ${describeValue(w.removeError)}`;

  if (w.removeErrorAt !== undefined && !isDateString(w.removeErrorAt)) return `state record has removeErrorAt as ${describeValue(w.removeErrorAt)}`;

  if (w.removeFailures !== undefined && !(isJsonNumber(w.removeFailures) && Number.isInteger(w.removeFailures) && w.removeFailures >= 0)) {
    return `state record has removeFailures as ${describeValue(w.removeFailures)}`;
  }

  if (w.removalBlocked !== undefined && !Object.values<unknown>(RemovalBlock).includes(w.removalBlocked)) return `state record has removalBlocked as ${JSON.stringify(w.removalBlocked)}`;

  return undefined;
}

/** Why the cleanup and local review fields of a workspace record are wrong, or undefined. */
function reviewFault(w: JsonObject): string | undefined {
  if (w.cleanup !== undefined && !(isRecord(w.cleanup) && isString(w.cleanup.reason) && isString(w.cleanup.at) && isRecord(w.cleanup.heads))) {
    return `state record has cleanup as ${describeValue(w.cleanup)}`;
  }

  if (w.localReview !== undefined && !(isRecord(w.localReview) && isString(w.localReview.summary) && isString(w.localReview.at) && isRecord(w.localReview.heads))) {
    return `state record has localReview as ${describeValue(w.localReview)}`;
  }

  if (w.localReview?.risks !== undefined && !(Array.isArray(w.localReview.risks) && w.localReview.risks.every(isRiskMark))) {
    return `state record has localReview.risks as ${describeValue(w.localReview.risks)}`;
  }

  return undefined;
}

export function workspaceFault(w: Json | undefined): string | undefined {
  if (!isRecord(w)) return `state record is ${describeValue(w)}, not a mapping`;

  if (!isRecord(w.repos)) return `state record has ${w.repos === undefined ? "no repos" : `repos as ${describeValue(w.repos)}`}`;
  const fault = removalFault(w) ?? reviewFault(w);

  if (fault !== undefined) return fault;

  if (w.agent !== undefined && !isAgentKind(w.agent)) return `state record has agent as ${JSON.stringify(w.agent)}`;
  const launch = w.launch === undefined ? undefined : launchFault(w.launch);

  return launch === undefined ? undefined : `state record has a bad launch: ${launch}`;
}

/** `workspaceFault` as a type guard, for callers that need no message. */
export const isWorkspaceState = (w: unknown): w is WorkspaceState => isRecord(w) && workspaceFault(w) === undefined;

function writeState(s: State) {
  const tmp = `${statePath()}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(s, null, 2) + "\n");
  renameSync(tmp, statePath());
}

/**
 * Run `fn` holding the exclusive `wx` lock file at `path`: the one lock scheme every writer of a shared file uses, and the same protocol as
 * the Rust `StateLock`. A lock older than a minute is taken over; after `waitMs` it fails with `heldMessage`.
 */
export function withLockFile<T>(path: string, heldMessage: string, fn: () => T, waitMs = LOCK_WAIT_MS): T {
  const deadline = Date.now() + waitMs;
  let fd: number | undefined;

  while (fd === undefined) {
    try {
      fd = openSync(path, "wx");
    } catch (e: any) {
      if (e.code !== "EEXIST") throw e;

      try {
        if (Date.now() - statSync(path).mtimeMs > LOCK_STALE_MS) {
          rmSync(path, { force: true });
          continue;
        }
      } catch {}

      if (Date.now() > deadline) fail(heldMessage);
      Bun.sleepSync(50);
    }
  }

  try {
    return fn();
  } finally {
    closeSync(fd);
    rmSync(path, { force: true });
  }
}

/**
 * Read-modify-write state under an exclusive lock. If `fn` throws, nothing is
 * written, so claims are only recorded when the git operation succeeded.
 */
export function withState<T>(fn: (s: State) => T): T {
  mkdirSync(metaDir(), { recursive: true });

  return withLockFile(lockPath(), `state is locked (${lockPath()}); delete it if no ws command is running`, () => {
    const s = readState();
    const out = fn(s);
    writeState(s);

    return out;
  });
}

/**
 * Call `onChange` soon after state is written, so every pane sees a change together instead of on its next poll.
 * `writeState` renames a temp file into place, so this watches the directory, not the file. Returns a stop function.
 */
export function watchState(onChange: () => void, debounceMs = 50): () => void {
  mkdirSync(metaDir(), { recursive: true });
  let timer: ReturnType<typeof setTimeout> | undefined;

  const watcher = watch(metaDir(), (_event, filename) => {
    if (filename !== STATE_FILE) {
      return;
    }

    clearTimeout(timer);
    timer = setTimeout(onChange, debounceMs);
  });

  return () => {
    clearTimeout(timer);
    watcher.close();
  };
}

/** How long a removal mark hides the workspace before its worker has written its pid. */
export const REMOVING_GRACE_MS = 30_000;

/**
 * Whether `w` is being removed in the background right now. A mark whose worker died (no live pid once the
 * grace period is over) no longer counts, so a killed worker never hides a workspace for good.
 */
export function isRemoving(w: WorkspaceState, now = Date.now(), alive: (pid: number) => boolean = pidAlive): boolean {
  if (!w.removing) {
    return false;
  }

  if (w.removing.pid !== undefined) {
    return alive(w.removing.pid);
  }

  return now - Date.parse(w.removing.since) < REMOVING_GRACE_MS;
}

/** What a claim refusal adds about `owner`: one being removed lets the claim go once it is gone. */
export function holderNote(s: State, owner: string): string {
  const w = s.workspaces[owner];

  return w && isRemoving(w) ? ` (${owner} is being removed: run the same command again once it is gone)` : "";
}

/** Whether `w` is paused by `overbridge icebox`. */
/** The block `w` is frozen by, if any. */
export const blockOf = (w: WorkspaceState | undefined): Blocked | undefined => w?.iceboxed?.blocked;

export const isIceboxed = (w: WorkspaceState | undefined): boolean => w?.iceboxed !== undefined;

/** The agent workspace `w` runs; Claude for a record with none. */
export const agentOf = (w: WorkspaceState | undefined): AgentKind => w?.agent ?? AgentKind.Claude;

export function getWorkspace(s: State, ws: string): WorkspaceState {
  return s.workspaces[ws] ?? fail(`no workspace '${ws}'`);
}

/**
 * Another workspace whose claim on `repo` overlaps `want`. `coverOf` widens a
 * claim to everything it holds (worktree head, whole gh-stack stacks).
 */
export function claimOwner(
  s: State,
  repo: string,
  want: Cover,
  coverOf: (ws: string, c: Claim) => Cover,
  self: string,
): string | undefined {
  for (const [ws, w] of Object.entries(s.workspaces)) {
    const c = w.repos[repo];

    if (ws !== self && c && overlaps(coverOf(ws, c), want)) return ws;
  }
}
