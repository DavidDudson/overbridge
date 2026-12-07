import { CleanupCause, CleanupOutcome, type CleanupRecord } from "./cleanup-log";
import { icebox, thaw } from "./icebox";
import { isOrchestrationTab } from "./orchestration";
import { blockOf, type Blocked, describeBlocker, IceboxReason, type Blocker, getWorkspace, isIceboxed, isPrBlocked, isRemoving, readState, type State, withState, type WorkspaceBlocked, type WorkspaceBlocker } from "./state";
import { claimedCache } from "./top";
import { errorMessage, fail, log } from "./util";

/** What the sweep does with one blocked workspace. */
export const BlockVerdict = {
  /** The blocker is still open: keep waiting. */
  Wait: "wait",
  /** The blocker's PRs merged: thaw the workspace. */
  Merged: "merged",
  /** The blocker is gone and nothing says it merged: surface it, thaw nothing. */
  Gone: "gone",
} as const;

export type BlockVerdict = (typeof BlockVerdict)[keyof typeof BlockVerdict];

export interface BlockFacts {
  /** The blocker workspace is still in state. */
  present: boolean;
  /** Its claimed PRs have all merged (its top cache). */
  merged: boolean;
  /** Finished removals, newest last. */
  cleanups: readonly CleanupRecord[];
  /** When the block was set (ISO): removals before it belong to an older workspace of that name. */
  since: string;
}

/** One decision: the verdict and the reason to log. */
export interface BlockDecision {
  verdict: BlockVerdict;
  why: string;
}

/** Each handled workspace's verdict. */
export type BlockResults = Record<string, BlockVerdict>;

/** Decide one blocked workspace. A blocker removed by the merged-PR sweep merged; any other removal is not a merge. */
export function blockVerdict(blocked: Pick<WorkspaceBlocked, "on">, facts: BlockFacts): BlockDecision {
  const name = blocked.on.ws;

  if (facts.present) {
    return facts.merged ? { verdict: BlockVerdict.Merged, why: `${name} merged` } : { verdict: BlockVerdict.Wait, why: `${name} is still open` };
  }

  const since = Date.parse(facts.since);
  // a record from before the block belongs to an older workspace of that name (an unreadable `since` keeps every record)
  const removal = facts.cleanups.findLast((c) => c.ws === name && c.outcome === CleanupOutcome.Removed && (Number.isNaN(since) || c.atMs >= since));

  if (removal?.cause === CleanupCause.Merged) {
    return { verdict: BlockVerdict.Merged, why: `${name} merged and was cleaned up` };
  }

  return { verdict: BlockVerdict.Gone, why: removal ? `${name} was removed (${removal.cause}) without merging` : `${name} is gone and no merge was recorded` };
}

/** Why `caller` may not block `ws`: an agent may freeze only its own workspace, the orchestrator any. */
export const blockCallerRefusal = (caller: { ws?: string | undefined; agent: boolean }, ws: string): string | undefined =>
  caller.agent && caller.ws !== ws && !(caller.ws && isOrchestrationTab(caller.ws)) ? "an agent can block only its own workspace" : undefined;

/** Why `ws` cannot be blocked on `on`; undefined when it can. Follows the chain of blocks so two workspaces never wait on each other. */
export function blockRefusal(state: State, ws: string, on: string): string | undefined {
  if (ws === on) return `${ws} cannot be blocked on itself`;

  if (isOrchestrationTab(ws) || isOrchestrationTab(on)) return "an orchestration tab can neither be blocked nor block";

  const blocker = state.workspaces[on];

  if (!blocker) return `no workspace '${on}' to wait on`;

  if (isRemoving(blocker)) return `${on} is being removed`;

  for (let at: string | undefined = on, hops = 0; at !== undefined && hops <= Object.keys(state.workspaces).length; hops++) {
    if (at === ws) return `${on} is itself waiting on ${ws}: a cycle would never thaw`;
    const next: Blocked | undefined = blockOf(state.workspaces[at]);
    at = next && !isPrBlocked(next) ? next.on.ws : undefined;
  }
}

/** The blocker's claim to remember: its single claimed branch, whose PR the sweep watches. */
export function blockerOf(state: State, on: string): WorkspaceBlocker {
  const claims = Object.entries(getWorkspace(state, on).repos).filter(([, c]) => c.branch);
  const only = claims.length === 1 ? claims[0] : undefined;

  if (!only) return { ws: on };

  const [repo, c] = only;

  const blocker: WorkspaceBlocker = { ws: on, repo };

  if (c.branch) blocker.branch = c.branch;

  if (c.pr) blocker.pr = c.pr;

  return blocker;
}

/**
 * Freeze `ws` until `on` merges: `icebox` (refuses unsaved work, stops apps and checks, writes the handoff, closes the tab)
 * with the blocker recorded. Returns the handoff path.
 */
export async function block(ws: string, on: string, deps?: Parameters<typeof icebox>[2]): Promise<string> {
  const state = readState();
  const w = getWorkspace(state, ws);
  const refusal = blockRefusal(state, ws, on);

  if (refusal) fail(refusal);

  if (isIceboxed(w)) fail(`${ws} is already ${blockOf(w) ? "blocked" : "iceboxed"}`);

  const blocker = blockerOf(state, on);
  const next = `You are blocked on ${describeBlocker(blocker)}; overbridge thaws you when it merges. If you were thawed by hand, check whether it has, then carry on`;

  return icebox(ws, { reason: IceboxReason.Blocked, blocked: { on: blocker }, next }, deps);
}

export interface ResolveDeps {
  state: () => State;
  merged: (ws: string) => boolean;
  thaw: (ws: string, prompt: string) => void;
  /** Record that the blocker is gone without a merge. */
  gone: (ws: string, why: string) => void;
}

export const defaultResolveDeps = (): ResolveDeps => ({
  state: readState,
  merged: (ws) => Boolean(claimedCache(ws).merged),
  thaw: (ws, prompt) => thaw(ws, { prompt }),
  gone: markBlockerGone,
});

/** Record that `ws`'s blocker went without merging, once. */
export const markBlockerGone = (ws: string, why: string): void =>
  withState((s) => {
    const w = s.workspaces[ws];
    const b = w?.iceboxed?.blocked;

    if (w?.iceboxed && b && !b.gone) w.iceboxed = { ...w.iceboxed, blocked: { ...b, gone: { at: new Date().toISOString(), why } } };
  });

export const mergedPrompt = (b: Blocker): string =>
  `The workspace you were blocked on, ${describeBlocker(b)}, has merged. Merge the latest default branch into your branch, then carry on with the work you were waiting to do.`;

/**
 * Thaw each blocked workspace whose blocker merged, and surface (once) each whose blocker went without merging.
 * Run by the merged-PR sweep. One workspace's failure never stops the rest; a failed thaw is retried next pass.
 * Returns each handled workspace's verdict.
 */
export function resolveBlocked(deps: ResolveDeps = defaultResolveDeps()) {
  const state = deps.state();
  const result: BlockResults = {};

  for (const [ws, w] of Object.entries(state.workspaces)) {
    const blocked = blockOf(w);

    // a surfaced block is looked at again: removal deletes the workspace before it logs the merge, so a pass in between reads "gone"
    // a PR blocker is the watch's (`resolvePrBlockers`): the sweep reads no GitHub
    if (!blocked || isPrBlocked(blocked) || isRemoving(w)) continue;

    const { on } = blocked;

    try {
      const { verdict, why } = blockVerdict(blocked, {
        present: state.workspaces[on.ws] !== undefined,
        merged: state.workspaces[on.ws] !== undefined && deps.merged(on.ws),
        cleanups: state.cleanups ?? [],
        since: w.iceboxed?.since ?? "",
      });

      if (blocked.gone && verdict !== BlockVerdict.Merged) continue;

      result[ws] = verdict;

      if (verdict === BlockVerdict.Merged) {
        deps.thaw(ws, mergedPrompt(blocked.on));
        log(`thawed ${ws}: ${why}`);
      } else if (verdict === BlockVerdict.Gone) {
        deps.gone(ws, why);
        log(`${ws} stays frozen: ${why}; \`overbridge thaw ${ws}\` or block it on something else`);
      }
    } catch (e) {
      log(`${ws}: block check failed: ${errorMessage(e)}`);
    }
  }

  return result;
}
