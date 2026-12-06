import { failureOf, type StatusFailure } from "./pr-status";
import type { RunResult } from "./util";

/**
 * `overbridge stack sync [--continue]`: the restack loop of `gh-stack` in one call. Every layer is lined up with origin (`stack verify --fix`),
 * then `gh stack sync` fetches, rebases the whole stack onto its bases, pushes with a lease and syncs PR state, and the PR of the layer at HEAD is
 * recorded. It stops at the first conflict, leaves the rebase in place and names the files and the command that carries on
 * (`stack sync --continue`). Every step is idempotent: a stack that is in line does nothing. Pure over injected deps.
 */

export interface SyncLayer {
  branch: string;
  pr?: number | undefined;
}

export interface StackSyncDeps {
  /** The local stack's layers, bottom first; empty when the branch is not stacked. */
  layers: () => SyncLayer[];
  /** `stack verify --fix` over `branches`: ok, or what stops a push. */
  verify: (branches: string[]) => { ok: boolean; why: string };
  /** `gh stack <args>`, with the editor off. */
  gh: (args: string[]) => RunResult;
  git: (args: string[]) => RunResult;
  /** A rebase is open in the worktree. */
  rebasing: () => boolean;
  /** `overbridge pr`: the claim follows HEAD's layer and its PR is recorded. */
  record: () => void;
}

export interface StackSyncDone {
  ok: true;
  done: string[];
  layers: SyncLayer[];
}

export type StackSyncResult = StackSyncDone | (StatusFailure & { files?: string[]; branch?: string });

const AGAIN = "overbridge stack sync";

const unmerged = (deps: StackSyncDeps): string[] => deps.git(["diff", "--name-only", "--diff-filter=U"]).stdout.split("\n").filter(Boolean);

const said = (r: RunResult): string => (r.stdout + "\n" + r.stderr).trim();

function conflict(deps: StackSyncDeps, out: string, done: string[]): StackSyncResult {
  const files = unmerged(deps);
  const branch = /Resolve conflicts on (\S+?)(?:,|\s|$)/.exec(out)?.[1];
  const failure: StackSyncResult = failureOf("conflict", "conflicts in " + (files.join(", ") || "the rebase"), "resolve each file by intent, git add it, then run " + AGAIN + " --continue", done);

  if (files.length > 0) failure.files = files;

  if (branch !== undefined) failure.branch = branch;

  return failure;
}

/** Record the PR at HEAD and read the layers back. */
function finish(deps: StackSyncDeps, done: string[]): StackSyncResult {
  try {
    deps.record();
    done.push("recorded");
  } catch (e) {
    done.push("not recorded: " + (e instanceof Error ? e.message : String(e)));
  }

  return { ok: true, done, layers: deps.layers() };
}

export function stackSync(carryOn: boolean, deps: StackSyncDeps): StackSyncResult {
  const done: string[] = [];
  const layers = deps.layers();

  if (layers.length < 2 && !deps.rebasing()) return failureOf("stack", "this branch is not in a gh stack", "overbridge sync-main", done);

  if (carryOn) {
    if (!deps.rebasing()) return failureOf("continue", "no rebase is in progress", AGAIN, done);

    if (unmerged(deps).length > 0) return conflict(deps, "", done);
    const next = deps.gh(["rebase", "--continue"]);

    if (!next.ok) return unmerged(deps).length > 0 || /conflict/i.test(said(next)) ? conflict(deps, said(next), done) : failureOf("continue", said(next) || "gh stack rebase --continue failed", "fix what it reports, then run " + AGAIN + " --continue", done);
    done.push("rebase continued");
    const pushed = deps.gh(["push"]);

    if (!pushed.ok) return failureOf("push", said(pushed) || "gh stack push failed", "overbridge stack verify, then gh stack push", done);
    done.push("pushed");

    return finish(deps, done);
  }

  if (deps.rebasing()) return failureOf("sync", "a rebase is already in progress", "resolve it, then run " + AGAIN + " --continue", done);
  const verified = deps.verify(layers.map((l) => l.branch));

  if (!verified.ok) return failureOf("verify", verified.why, "overbridge stack verify --fix, and ask the user about a diverged layer", done);
  done.push("verified " + layers.length + " layer(s)");
  const synced = deps.gh(["sync"]);

  if (!synced.ok) {
    const out = said(synced);

    if (!/conflict/i.test(out) && !deps.rebasing()) return failureOf("sync", out || "gh stack sync failed", "fix what it reports, then run " + AGAIN, done);

    // sync restores every branch on a conflict: rebase once more to leave the conflict where it can be resolved
    if (!deps.rebasing()) {
      const again = deps.gh(["rebase"]);

      if (again.ok) return failureOf("sync", out, "fix what it reports, then run " + AGAIN, done);

      return conflict(deps, said(again), done);
    }

    return conflict(deps, out, done);
  }

  done.push("synced");

  return finish(deps, done);
}
