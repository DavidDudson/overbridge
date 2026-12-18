import { CleanupCause, CleanupOutcome, type CleanupRecord } from "./cleanup-log";
import { thaw } from "./icebox";
import { blockOf, describeBlocker, type Blocker, isPrBlocked, isRemoving, readState, type State, withState, type WorkspaceBlocked } from "./state";
import { claimedCache } from "./top";
import { errorMessage, log } from "./util";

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
type BlockResults = Record<string, BlockVerdict>;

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

export interface ResolveDeps {
  state: () => State;
  merged: (ws: string) => boolean;
  thaw: (ws: string, prompt: string) => void;
  /** Record that the blocker is gone without a merge. */
  gone: (ws: string, why: string) => void;
}

const defaultResolveDeps = (): ResolveDeps => ({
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
