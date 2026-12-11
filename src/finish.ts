import { existsSync } from "node:fs";
import { openProposals } from "./change-proposal-store";
import { getRepo } from "./config";
import * as git from "./git";
import { metaDir, worktreePath } from "./paths";
import { getWorkspace, readState } from "./state";
import { claimedCache, noUnsavedWork, type TopCache } from "./top";

/**
 * An agent that stopped is finished only when nothing is left. Otherwise it stalled, and the sidebar counts it as wanting you. Watching (`src/watch.ts`) takes over a finished workspace whose PR is open.
 */
export const Finish = { Finished: "finished", Stalled: "stalled" } as const;

export type Finish = (typeof Finish)[keyof typeof Finish];

export interface FinishFacts {
  /** No uncommitted, stashed or unpushed work. */
  clean: boolean;
  /** Every claimed PR is open. */
  prsOpen: boolean;
  /** Every claimed PR has merged. */
  merged: boolean;
  /** A claimed branch holds commits past its default branch: work that still needs a PR. */
  ahead: boolean;
  openProposals?: number;
}

/** Finished when everything is pushed and either the PRs are open or merged, or there are no commits to raise one for. */
export const finishOf = (f: FinishFacts): Finish => (f.clean && !f.openProposals && (f.prsOpen || f.merged || !f.ahead) ? Finish.Finished : Finish.Stalled);

/** How long one sidebar trusts a finish check, or a failed one, before running git again. */
export const FINISH_RECHECK_MS = 30_000;

export interface FinisherDeps {
  facts: (ws: string) => FinishFacts;
  now: () => number;
}

/** Whether any claimed branch of `ws` has commits past its repo's default branch; a branch git cannot read counts as ahead. */
export function claimsAhead(ws: string): boolean {
  return Object.entries(getWorkspace(readState(), ws).repos).some(([repo, claim]) => {
    const wt = worktreePath(ws, repo);

    if (!claim.branch || !existsSync(wt)) {
      return false;
    }

    const past = git.commitsPast(wt, `origin/${git.defaultBranch(getRepo(repo))}`);

    return past === undefined || past > 0;
  });
}

const factsOf = (ws: string, cache: Pick<TopCache, "prsOpen" | "merged"> = claimedCache(ws)): FinishFacts => ({
  // a squash merge leaves the branch's commits on no remote branch, so a merged workspace is judged against its PR heads
  clean: noUnsavedWork(ws, cache),
  prsOpen: cache.prsOpen === true,
  merged: cache.merged !== undefined,
  ahead: cache.prsOpen || cache.merged ? false : claimsAhead(ws),
  openProposals: openProposals(metaDir(), ws),
});

/** Judges each stopped workspace, memoised per workspace for `FINISH_RECHECK_MS` since it runs git. */
export function createFinisher(deps: FinisherDeps = { facts: factsOf, now: Date.now }): (stopped: readonly string[]) => ReadonlyMap<string, Finish> {
  const memos = new Map<string, { atMs: number; finish: Finish | undefined }>();

  const judge = (ws: string, now: number): Finish | undefined => {
    const memo = memos.get(ws);

    if (memo && now - memo.atMs < FINISH_RECHECK_MS) {
      return memo.finish;
    }

    try {
      const finish = finishOf(deps.facts(ws));
      memos.set(ws, { atMs: now, finish });

      return finish;
    } catch {
      // a workspace git cannot read gets no verdict, and its card keeps the plain agent state until the next recheck
      memos.set(ws, { atMs: now, finish: undefined });

      return undefined;
    }
  };

  return (stopped) => {
    const now = deps.now();

    const out = new Map(stopped.flatMap((ws) => {
      const finish = judge(ws, now);

      return finish ? [[ws, finish] as const] : [];
    }));

    const asked = new Set(stopped);
    [...memos.keys()].filter((ws) => !asked.has(ws)).forEach((ws) => memos.delete(ws));

    return out;
  };
}
