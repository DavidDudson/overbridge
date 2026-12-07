import { failureOf, type StatusFailure } from "./pr-status";
import { Status, type SyncResult } from "./sync-main";
import type { RunResult } from "./util";

/**
 * `overbridge pr sync [--rebase] [--continue] [--no-push]`: `merge-main`'s mechanical half in one call. `sync-main`, then a push when the
 * branch is ahead of its remote, then the `pr status` snapshot. Every step is idempotent: a current branch is not touched and a pushed one is
 * not pushed again. It stops at the first conflict and names the command that carries on (`pr sync --continue`); the skill keeps the judgement
 * of how a conflict resolves. Pure over injected deps.
 */

export const Progress = { Merge: "merge", Rebase: "rebase" } as const;

export type Progress = (typeof Progress)[keyof typeof Progress];

export interface PrSyncOptions {
  rebase: boolean;
  /** Finish the merge or rebase a conflict stopped. */
  continue: boolean;
  /** Skip the push (the checks run first). */
  noPush: boolean;
  /** The repo name `overbridge` commands take. */
  repo: string;
}

export interface PrSyncDeps {
  sync: (rebase: boolean) => SyncResult;
  git: (args: string[]) => RunResult;
  /** The operation git has stopped in the middle of, if any. */
  inProgress: () => Progress | undefined;
  /** The `pr status` snapshot, read fresh. */
  status: () => Promise<object>;
}

export interface PrSyncDone {
  ok: true;
  /** What each step did, in order. */
  done: string[];
  sync: { status: string; behind: number; backup?: string };
  pushed: boolean;
  /** Present when the snapshot could not be read after the sync. */
  statusError?: string;
  status?: object;
}

export type PrSyncResult = PrSyncDone | (StatusFailure & { files?: string[] });

const again = (o: PrSyncOptions): string => "overbridge pr sync " + o.repo + (o.rebase ? " --rebase" : "") + (o.noPush ? " --no-push" : "");

const unmerged = (deps: PrSyncDeps): string[] => deps.git(["diff", "--name-only", "--diff-filter=U"]).stdout.split("\n").filter(Boolean);

const conflict = (o: PrSyncOptions, files: string[], done: string[]): PrSyncResult => ({
  ...failureOf("conflict", "conflicts in " + files.join(", "), "resolve each file by intent, git add it, then run " + again(o) + " --continue", done),
  files,
});

/** Finish what a conflict stopped, once every file is resolved. */
function carryOn(o: PrSyncOptions, deps: PrSyncDeps, done: string[]): PrSyncResult | { kind: Progress } {
  const kind = deps.inProgress();

  if (kind === undefined) return failureOf("continue", "no merge or rebase is in progress", again(o), done);
  const files = unmerged(deps);

  if (files.length > 0) return conflict(o, files, done);
  const result = kind === Progress.Merge ? deps.git(["commit", "--no-edit"]) : deps.git(["-c", "core.editor=true", "rebase", "--continue"]);

  if (!result.ok) {
    const more = unmerged(deps);

    return more.length > 0 ? conflict(o, more, done) : failureOf("continue", result.stderr || result.stdout || "git failed", "fix what git reports, then run " + again(o) + " --continue", done);
  }

  done.push("continued the " + kind);

  return { kind };
}

/** Push when the branch is ahead of its remote (or has none); a rewritten branch goes with a lease. */
function push(o: PrSyncOptions, deps: PrSyncDeps, rewritten: boolean, done: string[]): { pushed: boolean } | { stop: PrSyncResult } {
  const upstream = deps.git(["rev-parse", "--abbrev-ref", "@{u}"]);
  const ahead = upstream.ok ? Number(deps.git(["rev-list", "--count", "@{u}..HEAD"]).stdout) || 0 : 1;

  if (ahead === 0 && !rewritten) {
    done.push("push: already up to date");

    return { pushed: false };
  }

  const args = upstream.ok ? ["push", ...(rewritten ? ["--force-with-lease"] : [])] : ["push", "-u", "origin", "HEAD"];
  const pushed = deps.git(args);

  if (!pushed.ok) return { stop: failureOf("push", pushed.stderr || pushed.stdout || "git push failed", "fix what git reports, then run " + again(o), done) };
  done.push("pushed" + (rewritten ? " (force-with-lease)" : ""));

  return { pushed: true };
}

export async function prSync(o: PrSyncOptions, deps: PrSyncDeps): Promise<PrSyncResult> {
  const done: string[] = [];
  let sync: PrSyncDone["sync"];
  let rewritten = o.rebase;

  if (o.continue) {
    const carried = carryOn(o, deps, done);

    if ("ok" in carried) return carried;
    rewritten = carried.kind === Progress.Rebase;
    sync = { status: carried.kind === Progress.Rebase ? Status.Rebased : Status.Merged, behind: 0 };
  } else {
    const result = deps.sync(o.rebase);

    // a merge or rebase left open is carried on, not started over
    if (result.status === Status.Refused && deps.inProgress() !== undefined) return failureOf("continue", result.reason ?? "a merge or rebase is in progress", "resolve and git add the files, then run " + again(o) + " --continue", done);

    if (result.status === Status.Refused) return failureOf("sync", result.reason ?? "refused", /gh stack/.test(result.reason ?? "") ? "overbridge stack sync" : "fix what it says, then run " + again(o), done);

    if (result.status === Status.Conflict) return conflict(o, result.files ?? [], done);
    done.push("sync-main: " + result.status + (result.behind ? " (" + result.behind + " behind)" : ""));
    rewritten = result.status === Status.Rebased;
    sync = { status: result.status, behind: result.behind ?? 0 };

    if (result.backup !== undefined) sync.backup = result.backup;
  }

  let pushed = false;

  if (o.noPush) done.push("push: skipped");
  else {
    const p = push(o, deps, rewritten, done);

    if ("stop" in p) return p.stop;
    pushed = p.pushed;
  }

  const out: PrSyncDone = { ok: true, done, sync, pushed };

  try {
    out.status = await deps.status();
  } catch (e) {
    out.statusError = e instanceof Error ? e.message : String(e);
  }

  return out;
}
