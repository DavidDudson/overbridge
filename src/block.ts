import { CleanupCause, CleanupOutcome, type CleanupRecord } from "./cleanup-log";
import { icebox, thaw } from "./icebox";
import { isOrchestrationTab } from "./orchestration";
import { blockOf, type Blocked, type Iceboxed, iceboxReason, IceboxReason, type Blocker, getWorkspace, isIceboxed, isRemoving, readState, type State, withState } from "./state";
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

/** Decide one blocked workspace. A blocker removed by the merged-PR sweep merged; any other removal is not a merge. */
export function blockVerdict(blocked: Blocked, facts: BlockFacts): { verdict: BlockVerdict; why: string } {
  const name = blocked.on.ws;

  if (facts.present) {
    return facts.merged ? { verdict: BlockVerdict.Merged, why: `${name} merged` } : { verdict: BlockVerdict.Wait, why: `${name} is still open` };
  }

  const since = Date.parse(facts.since);
  const removal = facts.cleanups.findLast((c) => c.ws === name && c.outcome === CleanupOutcome.Removed && !(c.atMs < since));

  if (removal?.cause === CleanupCause.Merged) {
    return { verdict: BlockVerdict.Merged, why: `${name} merged and was cleaned up` };
  }

  return { verdict: BlockVerdict.Gone, why: removal ? `${name} was removed (${removal.cause}) without merging` : `${name} is gone and no merge was recorded` };
}

/** Why `ws` cannot be blocked on `on`; undefined when it can. Follows the chain of blocks so two workspaces never wait on each other. */
export function blockRefusal(state: State, ws: string, on: string): string | undefined {
  if (ws === on) return `${ws} cannot be blocked on itself`;
  if (isOrchestrationTab(ws) || isOrchestrationTab(on)) return "an orchestration tab can neither be blocked nor block";

  const blocker = state.workspaces[on];

  if (!blocker) return `no workspace '${on}' to wait on`;
  if (isRemoving(blocker)) return `${on} is being removed`;

  for (let at: string | undefined = on, hops = 0; at !== undefined && hops <= Object.keys(state.workspaces).length; hops++) {
    if (at === ws) return `${on} is itself waiting on ${ws}: a cycle would never thaw`;
    at = blockOf(state.workspaces[at])?.on.ws;
  }
}

/** The blocker's claim to remember: its single claimed branch, whose PR the sweep watches. */
export function blockerOf(state: State, on: string): Blocker {
  const claims = Object.entries(getWorkspace(state, on).repos).filter(([, c]) => c.branch);
  const only = claims.length === 1 ? claims[0] : undefined;

  if (!only) return { ws: on };

  const [repo, c] = only;

  return { ws: on, repo, ...(c.branch ? { branch: c.branch } : {}), ...(c.pr ? { pr: c.pr } : {}) };
}

export const describeBlocker = (b: Blocker): string => `${b.ws}${b.branch ? ` (${b.repo ? `${b.repo}:` : ""}${b.branch}${b.pr ? ` #${b.pr}` : ""})` : ""}`;

/** What to show for an iceboxed workspace: what it waits on, that its blocker vanished, or its plain reason (frozen, paused). */
export const iceboxLabel = (i: Iceboxed): string => (iceboxReason(i) === IceboxReason.Blocked && i.blocked ? blockedLabel(i.blocked) : iceboxReason(i));

/** A frozen workspace's status text: what it waits on, or that its blocker vanished. */
export const blockedLabel = (b: Blocked): string => (b.gone ? `blocker ${b.on.ws} removed, not merged` : `blocked on ${describeBlocker(b.on)}`);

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
  now: () => Date;
}

export const defaultResolveDeps = (): ResolveDeps => ({
  state: readState,
  merged: (ws) => Boolean(claimedCache(ws).merged),
  thaw: (ws, prompt) => thaw(ws, { prompt }),
  gone: (ws, why) =>
    withState((s) => {
      const w = s.workspaces[ws];
      const b = w?.iceboxed?.blocked;

      if (w?.iceboxed && b && !b.gone) w.iceboxed = { ...w.iceboxed, blocked: { ...b, gone: { at: new Date().toISOString(), why } } };
    }),
  now: () => new Date(),
});

export const mergedPrompt = (b: Blocker): string =>
  `The workspace you were blocked on, ${describeBlocker(b)}, has merged. Merge the latest default branch into your branch, then carry on with the work you were waiting to do.`;

/**
 * Thaw each blocked workspace whose blocker merged, and surface (once) each whose blocker went without merging.
 * Run by the merged-PR sweep. One workspace's failure never stops the rest; a failed thaw is retried next pass.
 * Returns each handled workspace's verdict.
 */
export function resolveBlocked(deps: ResolveDeps = defaultResolveDeps()): Record<string, BlockVerdict> {
  const state = deps.state();
  const result: Record<string, BlockVerdict> = {};

  for (const [ws, w] of Object.entries(state.workspaces)) {
    const blocked = blockOf(w);

    if (!blocked || blocked.gone || isRemoving(w)) continue;

    try {
      const { verdict, why } = blockVerdict(blocked, {
        present: state.workspaces[blocked.on.ws] !== undefined,
        merged: state.workspaces[blocked.on.ws] !== undefined && deps.merged(blocked.on.ws),
        cleanups: state.cleanups ?? [],
        since: w.iceboxed?.since ?? "",
      });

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
