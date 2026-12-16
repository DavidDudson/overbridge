import type { RunResult } from "./util";

/**
 * `overbridge stack verify`: the check `gh stack init/link/add/push/submit` needs first. Each lower branch of a stack is lined
 * up with origin (a stale local copy would be force-pushed over the real one, and GitHub closes its PR), then the push is
 * checked to drop nothing from origin. `git` is injected, so tests use a real temp repo or a fake.
 */

export const Action = {
  /** Not on origin yet: nothing to lose. */
  NotPushed: "not-pushed",
  /** No local copy: origin's is taken. */
  Create: "create",
  /** Local is behind origin: moved to it. */
  FastForward: "fast-forward",
  /** Local is equal to or ahead of origin: unpushed work, kept. */
  Keep: "keep",
  /** Neither contains the other: the user decides which side is right. */
  Diverged: "diverged",
} as const;

export type Action = (typeof Action)[keyof typeof Action];

interface LayerResult {
  branch: string;
  action: Action;
  /** Whether `--fix` applied the action. */
  applied: boolean;
  /** Origin commits with no equal patch on the local branch: a push would drop them. */
  drops: number;
  /** Why a push is not safe, when it is not. */
  stop?: string;
}

export interface StackVerify {
  ok: boolean;
  layers: LayerResult[];
}

export type Git = (args: string[]) => RunResult;

/** How a local branch stands against `origin/<branch>`. */
function actionFor(git: Git, branch: string): Action {
  // fully qualified: a tag named like the branch would win a short name
  const local = `refs/heads/${branch}`;
  const remote = `refs/remotes/origin/${branch}`;

  if (!git(["rev-parse", "-q", "--verify", remote]).ok) return Action.NotPushed;

  if (!git(["show-ref", "-q", "--verify", local]).ok) return Action.Create;

  if (git(["merge-base", "--is-ancestor", local, remote]).ok) {
    // equal is an ancestor both ways
    const equal = git(["merge-base", "--is-ancestor", remote, local]).ok;

    return equal ? Action.Keep : Action.FastForward;
  }

  return git(["merge-base", "--is-ancestor", remote, local]).ok ? Action.Keep : Action.Diverged;
}

/** Origin commits of `branch` with no equal patch locally; compares patches, so a rewritten branch still passes. */
function dropCount(git: Git, branch: string): number | undefined {
  const r = git(["cherry", `refs/heads/${branch}`, `refs/remotes/origin/${branch}`]);

  return r.ok ? r.stdout.split("\n").filter((l) => l.startsWith("+")).length : undefined;
}

/** Apply a create or fast-forward under `--fix`, or say to run with it; sets `result.stop` when the layer cannot be moved. */
function repairLayer(git: Git, branch: string, fix: boolean, result: LayerResult): boolean {
  const create = result.action === Action.Create;

  if (!fix) {
    result.stop = `${branch} is ${create ? "missing locally" : "behind origin"}: run with --fix`;

    return false;
  }

  const moved = create ? git(["branch", branch, `refs/remotes/origin/${branch}`]) : git(["branch", "-f", branch, `refs/remotes/origin/${branch}`]);

  // a branch another workspace holds cannot be moved: that is the right outcome, so say so
  if (moved.ok) return true;

  result.stop = `${branch} could not be moved to origin/${branch}: ${moved.stderr || "another workspace may hold it"}`;

  return false;
}

/** Check that pushing `branch` drops nothing from origin. */
function checkDrops(git: Git, branch: string, result: LayerResult): void {
  const drops = dropCount(git, branch);

  if (drops === undefined) result.stop = `could not compare ${branch} with origin/${branch}: git cherry failed`;
  else result.drops = drops;

  if (result.drops > 0) result.stop = `pushing ${branch} would drop ${result.drops} commits from origin/${branch}`;
}

function judgeLayer(git: Git, branch: string, fix: boolean): LayerResult {
  const action = actionFor(git, branch);
  const result: LayerResult = { branch, action, applied: false, drops: 0 };

  if (action === Action.Diverged) {
    // the count tells a rewrite that kept every patch (drops 0) from one that lost work
    result.drops = dropCount(git, branch) ?? 0;
    result.stop = `${branch} and origin/${branch} have diverged (${result.drops} origin commits have no equal patch locally): ask which side is right`;
  } else if (action === Action.Create || action === Action.FastForward) {
    result.applied = repairLayer(git, branch, fix, result);
  }

  if (!result.stop && action !== Action.NotPushed) checkDrops(git, branch, result);

  return result;
}

/** Verify `below` (every branch under the head, bottom first). With `fix`, create and fast-forward moves are applied. */
export function verifyStack(git: Git, below: readonly string[], fix: boolean): StackVerify {
  const layers: LayerResult[] = [];

  for (const branch of below) {
    const result = judgeLayer(git, branch, fix);

    layers.push(result);

    // a stop leaves the layers above it unjudged: they stack on a branch that is not right yet
    if (result.stop) break;
  }

  return { ok: layers.every((l) => !l.stop), layers };
}

/** The explicit fetch of one lower branch into its tracking ref: `git fetch origin` alone follows `remote.origin.fetch`, which may not cover it. */
export const fetchArgs = (branch: string): string[] => ["fetch", "origin", `+refs/heads/${branch}:refs/remotes/origin/${branch}`, "--quiet"];

/** Fetch every lower branch; a branch origin does not have is simply not pushed. Returns the first real failure, if any. */
export function fetchLower(git: Git, below: readonly string[]): string | undefined {
  for (const branch of below) {
    const r = git(fetchArgs(branch));

    if (!r.ok && !/couldn't find remote ref/i.test(r.stderr)) return `could not fetch origin/${branch}, so the lower branches cannot be checked: ${r.stderr || "git fetch failed"}`;
  }

  return undefined;
}
