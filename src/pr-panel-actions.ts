import { mergePr, type PrTarget, rerunFailed, setAutoMerge, setReady, updateBranch } from "./pr-actions";
import { PrAction } from "./pr-stage";
import { spawnCwd } from "./util";

/** `owner/name#n` as its parts, or undefined. */
export function parseRef(ref: string): { repo: string; number: number } | undefined {
  const m = /^([^/\s#]+\/[^/\s#]+)#(\d+)$/.exec(ref);

  return m ? { repo: m[1]!, number: Number(m[2]) } : undefined;
}

const ACTIONS: readonly string[] = Object.values(PrAction);

export const isPrAction = (s: string): s is PrAction => ACTIONS.includes(s);

/** Whether an action's message reports success; a failure's message starts with `PR #n: ` and the cause. */
export const actionSucceeded = (message: string): boolean =>
  /^(merged|PR #\d+ (ready for review|back to draft)|\d+ PRs ready for review)/.test(message) || /^PR #\d+: (branch updated|auto-merge o(n|ff)|rerunning \d+)/.test(message);

/** Run one panel action on `ref` (`owner/name#n`). Returns the message to show: what happened or the first error line. `sha` is the head commit a rerun needs. */
export function runPanelAction(action: PrAction, ref: string, sha: string | undefined, dir = spawnCwd()): string {
  const parsed = parseRef(ref);

  if (!parsed) return `not a PR reference: ${ref}`;
  const target: PrTarget = { dir, number: parsed.number, stack: [], repo: parsed.repo };

  switch (action) {
    case PrAction.Merge:
      return mergePr(target);
    case PrAction.Ready:
      return setReady(target, true);
    case PrAction.Update:
      return updateBranch(target);
    case PrAction.Rerun:
      return sha ? rerunFailed(target, sha) : `PR #${parsed.number}: no head commit known; refresh first`;
    case PrAction.Auto:
      return setAutoMerge(target, true);
    case PrAction.NoAuto:
      return setAutoMerge(target, false);
  }
}
