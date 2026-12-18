import { existsSync } from "node:fs";
import { stopChecksFor } from "./check-queue";
import { getRepo } from "./config";
import * as git from "./git";
import { HandoffReason, handoffRows, thawFirstMessage, writeHandoff } from "./handoff";
import type { Mux } from "./mux";
import { landingTab } from "./next";
import { isOrchestrationTab } from "./orchestration";
import { worktreePath } from "./paths";
import { defaultDeps, leaveTab, type RemovalDeps, stopApps } from "./remove";
import { entries } from "./sidebar";
import { scaffold } from "./scaffold";
import { type Blocked, type DroppedRepo, IceboxReason, getWorkspace, isIceboxed, isRemoving, readState, withState } from "./state";
import { type HookContext, runHooks } from "./hooks";
import { requireTab, TabFocus } from "./tab";
import { errorMessage, fail, log } from "./util";


export interface IceboxDeps extends Pick<RemovalDeps, "mux"> {
  stopApps: (ws: string) => Promise<void>;
  stopChecks: (ws: string) => Promise<number>;
}

const defaultIceboxDeps = (): IceboxDeps => {
  const { mux } = defaultDeps();

  return { mux, stopApps, stopChecks: stopChecksFor };
};

/** Repos of `ws` holding uncommitted changes or unpushed commits. */
export function unsavedRepos(ws: string): string[] {
  return Object.keys(getWorkspace(readState(), ws).repos).filter((repo) => {
    const wt = worktreePath(ws, repo);

    return existsSync(wt) && (git.isDirty(wt) || git.hasUnpushed(wt));
  });
}

const dirtyRepos = (ws: string): string[] => Object.keys(getWorkspace(readState(), ws).repos).filter((repo) => existsSync(worktreePath(ws, repo)) && git.isDirty(worktreePath(ws, repo)));

/** What `icebox` is asked for by the watch and `block`; `overbridge icebox` itself is Rust's. */
export interface IceboxOptions {
  /** Freeze it as waiting on another workspace (`overbridge block`); `thaw` clears it. */
  blocked?: Blocked | undefined;
  /** Why it is iceboxed; `frozen` by default, `blocked` when `blocked` is given. */
  reason?: IceboxReason | undefined;
  /** The handoff's Next line, in place of the thaw one. */
  next?: string | undefined;
}

/** Refuse when `ws` cannot be iceboxed as asked; true when the icebox is for waiting checks. */
function refuseIcebox(ws: string, opts: IceboxOptions): boolean {
  if (isOrchestrationTab(ws)) {
    fail(`${ws} is an orchestration tab; it cannot be iceboxed`);
  }

  const w = getWorkspace(readState(), ws);

  if (isRemoving(w)) {
    fail(`${ws} is being removed`);
  }

  if (isIceboxed(w)) {
    fail(`${ws} is already iceboxed`);
  }

  const forChecks = opts.reason === IceboxReason.CheckWait;
  const keepsCommits = opts.reason === IceboxReason.LocalReview;
  const unsaved = forChecks ? [] : keepsCommits ? dirtyRepos(ws) : unsavedRepos(ws);

  if (unsaved.length) {
    fail(keepsCommits ? `${ws} has uncommitted changes in ${unsaved.join(", ")}; commit first` : `${ws} has uncommitted changes or unpushed commits in ${unsaved.join(", ")}; commit and push first`);
  }

  return forChecks;
}

/**
 * Pause `ws`: refuse when any repo holds unsaved work, then stop its apps and queued checks, write a handoff, mark it
 * iceboxed in state (claims stay) and close its tab last, since the caller may be running inside it.
 * Returns the handoff path.
 */
export async function icebox(ws: string, opts: IceboxOptions = {}, deps: IceboxDeps = defaultIceboxDeps()): Promise<string> {
  const forChecks = refuseIcebox(ws, opts);

  await deps.stopApps(ws);

  if (!forChecks) {
    await deps.stopChecks(ws);
  }

  const handoff = writeHandoff({ ws, reason: HandoffReason.Icebox, next: opts.next ?? `\`overbridge thaw ${ws}\` was run; check each PR and branch, then carry on`, rows: handoffRows(ws) });
  withState((s) => {
    const current = getWorkspace(s, ws);
    s.workspaces[ws] = { ...current, iceboxed: { since: new Date().toISOString(), handoff, reason: opts.reason ?? (opts.blocked ? IceboxReason.Blocked : IceboxReason.Frozen), blocked: opts.blocked } };
  });

  if (deps.mux.inSession()) {
    const list = entries();
    leaveTab(ws, deps.mux.currentTab() === ws ? landingTab(list, ws) : undefined, deps.mux);
  }

  return handoff;
}

/** All-or-nothing: a failure undoes what it created, so the workspace stays iceboxed as it was. */
function restoreWorktrees(ws: string, dropped: DroppedRepo[]): void {
  const claims = getWorkspace(readState(), ws).repos;

  for (const { repo } of dropped) {
    if (existsSync(worktreePath(ws, repo))) {
      fail(`cannot thaw ${ws}: ${worktreePath(ws, repo)} already exists; move it away first`);
    }
  }

  const made: string[] = [];

  try {
    for (const { repo, branch } of dropped) {
      const spec = getRepo(repo);
      const wt = worktreePath(ws, repo);
      git.addWorktree(spec, wt);
      made.push(repo);
      const target = branch ?? claims[repo]?.branch;

      if (target) git.switchTo(wt, target, `origin/${git.defaultBranch(spec)}`);
    }
  } catch (e) {
    for (const repo of made) {
      try {
        git.removeWorktree(getRepo(repo), worktreePath(ws, repo), true);
      } catch (undo) {
        log(`could not undo ${ws}/${repo}: ${errorMessage(undo)}`);
      }
    }

    fail(`cannot thaw ${ws}: ${errorMessage(e)}`);
  }
}

export interface ThawOptions {
  /** A request for the thawed agent to carry out once it has read the handoff. */
  prompt?: string;
}

export interface ThawDeps {
  open: (ws: string, prompt: string) => void;
}

/** Opens the thawed tab in front, continuing the agent's conversation. */
export const thawDeps = (mux?: Mux): ThawDeps => ({ open: (ws, prompt) => requireTab(ws, prompt, TabFocus.Foreground, mux, true) });

/** Refuses with the reason, staying iceboxed, when a dropped worktree's folder is taken or its branch cannot be checked out. */
export function thaw(ws: string, opts: ThawOptions = {}, deps: ThawDeps = thawDeps()): void {
  const iceboxed = getWorkspace(readState(), ws).iceboxed;

  if (!iceboxed) {
    fail(`${ws} is not iceboxed`);
  }

  const dropped = iceboxed.dropped ?? [];
  restoreWorktrees(ws, dropped);
  withState((s) => {
    const { iceboxed: _, ...rest } = getWorkspace(s, ws);
    s.workspaces[ws] = rest;
  });

  if (dropped.length) {
    scaffold(ws);
    const claims = getWorkspace(readState(), ws).repos;

    for (const { repo } of dropped) {
      const { branch, pr } = claims[repo] ?? {};
      runHooks("post-add", { ws, repo });

      if (branch) {
        const vars: HookContext = { ws, repo, branch };

        if (pr) vars.pr = pr;
        runHooks("post-checkout", vars);
      }
    }
  }

  deps.open(ws, thawFirstMessage(opts.prompt));
  log(`${ws} thawed`);
}
