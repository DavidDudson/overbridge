import { AT_REST, readAgentDetail } from "./agent-state";
import { refreshTopSync } from "./ob-child";
import { readTurn } from "./gauge";
import { isDue } from "./stamp";
import { openProposals } from "./change-proposal-store";
import { metaDir } from "./paths";
import { gatherRmFacts } from "./rm-allow-run";
import { rmVerdict } from "./rm-allow";
import { resolveBlocked } from "./block";
import { isOrchestrationTab } from "./orchestration";
import { isAdmin } from "./admin";
import { CleanupCause } from "./cleanup-log";
import { beginRemoval, Landing } from "./remove";
import { isRemoving, RemovalBlock, readState, withState, type WorkspaceState } from "./state";
import { MERGE_SWEEP_MS } from "./sweep-trigger";
import { serverRefreshAll } from "./server-client";
import { claimedCache, noUnsavedWork, readTopCache, type TopCache } from "./top";
import { errorMessage, log } from "./util";

/** How long the first failed removal holds the sweep off; each further failure doubles it, up to `REMOVE_RETRY_MAX_MS`. */
export const REMOVE_RETRY_MS = 30 * 60_000;
export const REMOVE_RETRY_MAX_MS = 24 * 60 * 60_000;

/** Whether a recorded removal failure still holds the sweep off; an error with no time (an older build's) never does. */
const errorHolds = (w: WorkspaceState, now: number): boolean => {
  if (w.removeError === undefined || w.removeErrorAt === undefined) return false;

  const hold = Math.min(REMOVE_RETRY_MS * 2 ** Math.max((w.removeFailures ?? 1) - 1, 0), REMOVE_RETRY_MAX_MS);

  return now - Date.parse(w.removeErrorAt) < hold;
};

/** What the sweep knows of a workspace's agent session. */
interface AgentFacts {
  /**
   * The agent is mid-turn (or waiting on the user, or has tasks running) and has edited files this turn: it is building something, such as the next layer of a stack.
   * An agent that is watching, or doing post-merge housekeeping, has edited nothing, so it does not count.
   */
  working: boolean;
}

/** Whether removing the workspace would cut off useful work. Needless work (watching, post-merge cleanup) does not hold a merged workspace back. */
const agentActive = (agent: AgentFacts | undefined): boolean => agent?.working === true;

/** What the merged-PR sweep does with one workspace. */
export const Verdict = {
  /** Not every PR has merged, or the workspace is not the sweep's to remove. */
  Keep: "keep",
  /** Every PR merged, but a repo holds uncommitted changes, a stash, or a HEAD other than its PR's head. */
  MergedUnsaved: "merged-unsaved",
  /** Every PR merged and nothing is unsaved: remove it, stopping a busy agent. */
  Remove: "remove",
} as const;

export type Verdict = (typeof Verdict)[keyof typeof Verdict];

export interface VerdictInput {
  ws: string;
  workspace: WorkspaceState;
  cache: Pick<TopCache, "merged">;
  /** Whether git holds no unsaved work; called only once every PR has merged. */
  clean: () => boolean;
  now?: number;
  openProposals?: number;
  /** The agent session; undefined reads as no session. */
  agent?: AgentFacts;
}

/** The workspace holds one claim (a stack's layers share it); a workspace on several repos' branches is left to the user. */
const singleClaim = (w: WorkspaceState): boolean => Object.values(w.repos).filter((c) => c.branch).length === 1;

/**
 * Decide one workspace. Orchestration tabs, multi-claim workspaces, workspaces being removed and ones whose last removal failed within its backoff are kept.
 * A workspace whose agent is mid-turn and has edited files this turn is kept: a stack's next layer may be under way. An agent that is only watching or tidying up after the merge does not hold it back.
 */
export function verdictFor(input: VerdictInput): Verdict {
  const { ws, workspace, cache, clean, now = Date.now() } = input;

  if (isOrchestrationTab(ws) || isRemoving(workspace) || errorHolds(workspace, now) || !singleClaim(workspace) || !cache.merged || (input.openProposals ?? 0) > 0 || agentActive(input.agent)) {
    return Verdict.Keep;
  }

  if (!clean()) {
    return Verdict.MergedUnsaved;
  }

  return Verdict.Remove;
}

/** Every claimed branch has a PR, so the network check is worth making. */
export const everyClaimHasPr = (w: WorkspaceState): boolean => {
  const claims = Object.values(w.repos).filter((c) => c.branch);

  return claims.length > 0 && claims.every((c) => c.pr !== undefined);
};

/** The workspaces a sweep checks: one claim, with a PR, and none is being removed. */
const sweepCandidates = (): string[] =>
  Object.entries(readState().workspaces)
    .filter(([ws, w]) => !isOrchestrationTab(ws) && !w.review && !isAdmin(w) && !isRemoving(w) && singleClaim(w) && everyClaimHasPr(w))
    .map(([ws]) => ws);

/**
 * Workspaces with no PR to read whose agent marked them ready for cleanup (`overbridge cleanup mark`): a task that filed tickets, a spike that
 * came to nothing. They have no merge to wait for, so the mark is what finishes them. A workspace whose claims all have PRs is the PR check's.
 */
const markedCandidates = (): string[] =>
  Object.entries(readState().workspaces)
    .filter(([ws, w]) => w.cleanup !== undefined && !isOrchestrationTab(ws) && !w.review && !isAdmin(w) && !isRemoving(w) && !everyClaimHasPr(w))
    .map(([ws]) => ws);

/** Candidates whose cache is old enough for the sweep to refresh. */
export const staleCandidates = (now: number = Date.now()): string[] => sweepCandidates().filter((ws) => isDue(readTopCache(ws).at, now, MERGE_SWEEP_MS));

export interface SweepDeps {
  refresh: (ws: string) => void;
  /** Start removing `ws`; returns a refusal message, or undefined once under way. */
  remove: (ws: string, cause?: CleanupCause) => string | undefined;
  now: number;
}

export const defaultSweepDeps = (): SweepDeps => ({
  refresh: (ws) => {
    refreshTopSync(ws);
  },
  remove: (ws, cause = CleanupCause.Merged) => beginRemoval(ws, { landing: Landing.IfFocused, cause }),
  now: Date.now(),
});

/**
 * `overbridge top sweep` with the server: stale caches refresh through it first, and the sweep refreshes in-process only
 * the ones the server could not take (it was down, or on another version).
 */
export async function sweepWithServer(): Promise<Record<string, Verdict>> {
  const stale = staleCandidates();
  const unserved = new Set(await serverRefreshAll(stale));
  const local = defaultSweepDeps();
  const served = new Set(stale.filter((ws) => !unserved.has(ws)));

  return sweepMerged({ ...local, refresh: (ws) => (served.has(ws) ? undefined : local.refresh(ws)) });
}

/**
 * `overbridge top sweep`: refresh every single-claim workspace with a PR, remove the ones whose PR has merged with nothing unsaved and no agent building something,
 * and mark the ones held back by unsaved work. Returns each checked workspace's verdict.
 */
export function sweepMerged(deps: SweepDeps = defaultSweepDeps()) {
  const candidates = sweepCandidates();
  const verdicts = Object.fromEntries(candidates.map((ws) => [ws, checkOne(ws, deps)] as const));
  const marked = Object.fromEntries(markedCandidates().map((ws) => [ws, checkMarked(ws, deps)] as const));
  recordBlocks(verdicts);
  resolveBlocked();
  removeAll(marked, deps, CleanupCause.Cleanup, "marked ready for cleanup");
  removeAll(verdicts, deps, CleanupCause.Merged, "every PR has merged");

  return { ...verdicts, ...marked };
}

/** Start removing each workspace whose verdict is `Remove`, logging the refusal or `why`. */
function removeAll(verdicts: Record<string, Verdict>, deps: SweepDeps, cause: CleanupCause, why: string) {
  Object.entries(verdicts)
    .filter(([, v]) => v === Verdict.Remove)
    .forEach(([ws]) => {
      const refusal = deps.remove(ws, cause);
      log(refusal ?? `removing ${ws}: ${why}`);
    });
}

/** A marked workspace goes once the mark is live (no commit, push or PR since) and git holds nothing unsaved; a failed removal's backoff applies. */
function checkMarked(ws: string, deps: SweepDeps): Verdict {
  try {
    const workspace = readState().workspaces[ws];

    if (!workspace || errorHolds(workspace, deps.now)) return Verdict.Keep;

    return rmVerdict(ws, gatherRmFacts(ws)).ok ? Verdict.Remove : Verdict.Keep;
  } catch (e) {
    log(`${ws}: cleanup-mark check failed: ${errorMessage(e)}`);

    return Verdict.Keep;
  }
}

function checkOne(ws: string, deps: SweepDeps): Verdict {
  try {
    if (isDue(readTopCache(ws).at, deps.now, MERGE_SWEEP_MS)) {
      deps.refresh(ws);
    }

    const workspace = readState().workspaces[ws];

    if (!workspace) {
      return Verdict.Keep;
    }

    const cache = claimedCache(ws);

    const detail = readAgentDetail(ws, deps.now);
    const midTurn = detail !== undefined && (!AT_REST.has(detail.state) || detail.agents > 0);
    const agent: AgentFacts = { working: midTurn && (readTurn(ws)?.edits ?? 0) > 0 };

    return verdictFor({ ws, workspace, cache, clean: () => noUnsavedWork(ws, cache), now: deps.now, openProposals: openProposals(metaDir(), ws), agent });
  } catch (e) {
    log(`${ws}: merged-PR check failed: ${errorMessage(e)}`);

    return Verdict.Keep;
  }
}

/** Set or clear each workspace's "merged · unsaved work" mark, writing state only when a mark changes. */
function recordBlocks(verdicts: Record<string, Verdict>) {
  const wanted = (ws: string) => (verdicts[ws] === Verdict.MergedUnsaved ? RemovalBlock.MergedUnsaved : undefined);
  const changed = (s: ReturnType<typeof readState>) => Object.entries(s.workspaces).filter(([ws, w]) => w.removalBlocked !== wanted(ws));

  if (!changed(readState()).length) {
    return;
  }

  withState((s) => {
    changed(s).forEach(([ws, w]) => {
      const { removalBlocked: _, ...rest } = w;
      const block = wanted(ws);
      s.workspaces[ws] = block ? { ...rest, removalBlocked: block } : rest;
    });
  });
}
