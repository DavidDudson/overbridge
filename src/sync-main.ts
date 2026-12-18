import type { RunResult } from "./util";

/**
 * `overbridge sync-main [--rebase]`: the clean path of `merge-main`. It refuses what the skill refuses, fetches the default
 * branch on its own, and merges (or rebases, behind a backup branch). It stops at the first conflict and leaves it in place
 * for the skill to resolve by intent. It never pushes: the skill runs the checks first.
 */

export const Status = {
  Current: "current",
  Merged: "merged",
  Rebased: "rebased",
  Conflict: "conflict",
  Refused: "refused",
} as const;

export type Status = (typeof Status)[keyof typeof Status];

export interface SyncResult {
  status: Status;
  defaultBranch: string;
  /** Why it refused. */
  reason?: string;
  /** Commits the default branch had that this branch lacked. */
  behind?: number;
  /** The ref that restores the old tip after a rebase. */
  backup?: string;
  /** Unmerged files of a conflict. */
  files?: string[];
}

export interface SyncDeps {
  git: (args: string[]) => RunResult;
  /** Layers in this branch's local stack; 1 or 0 when it is not stacked. */
  stackLayers: (branch: string) => number;
  /** Whether a merge or rebase is already in progress. */
  inProgress: () => boolean;
}

/** Why the branch cannot be synced at all, or undefined when it can. */
function refusalReason(branch: string, defaultBranch: string, deps: SyncDeps): string | undefined {
  if (!branch) return "HEAD is detached";

  if (branch === defaultBranch) return `on the default branch ${defaultBranch}`;

  if (deps.inProgress()) return "a merge or rebase is already in progress: finish or abort it first";

  if (deps.git(["status", "--porcelain", "--untracked-files=no"]).stdout !== "") return "the working tree has uncommitted changes";

  if (deps.stackLayers(branch) > 1) return "the branch is in a gh stack: use gh stack sync, which cascades through every layer";

  return undefined;
}

export function syncMain(defaultBranch: string, rebase: boolean, deps: SyncDeps): SyncResult {
  const refuse = (reason: string): SyncResult => ({ status: Status.Refused, defaultBranch, reason });
  const git = (...args: string[]) => deps.git(args);
  const branch = git("branch", "--show-current").stdout;
  const reason = refusalReason(branch, defaultBranch, deps);

  if (reason) return refuse(reason);
  const fetched = git("fetch", "origin", defaultBranch);

  if (!fetched.ok) return refuse(`could not fetch origin ${defaultBranch}: ${fetched.stderr}`);
  const behind = Number(git("rev-list", "--count", `HEAD..origin/${defaultBranch}`).stdout) || 0;

  if (behind === 0) return { status: Status.Current, defaultBranch, behind };
  let backup: string | undefined;
  let result: RunResult;

  if (rebase) {
    backup = `${branch}-pre-rebase-backup`;
    const saved = git("branch", "-f", backup, "HEAD");

    // no backup, no rewrite: the old tip must stay recoverable
    if (!saved.ok) return { ...refuse(`could not make ${backup}: ${saved.stderr}`), behind };
    result = git("-c", "rerere.enabled=true", "rebase", `origin/${defaultBranch}`);
  } else result = git("-c", "rerere.enabled=true", "merge", "--no-edit", `origin/${defaultBranch}`);

  const done: SyncResult = { status: rebase ? Status.Rebased : Status.Merged, defaultBranch, behind };

  if (backup) done.backup = backup;

  if (result.ok) return done;
  const files = git("diff", "--name-only", "--diff-filter=U").stdout.split("\n").filter(Boolean);

  // a failure with nothing unmerged is not a conflict (a hook, a lock): surface git's own words
  if (files.length === 0) return { ...refuse(result.stderr || result.stdout || "git failed"), behind };

  return { ...done, status: Status.Conflict, files };
}
