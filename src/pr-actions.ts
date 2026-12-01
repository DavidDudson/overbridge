import { slugOfDir } from "./repo-slug";
import { MERGE_SETTINGS_TTL_MS, cachedValue } from "./value-cache";
import { run, type RunResult } from "./util";

type Exec = (cmd: string[], cwd: string) => RunResult;

const defaultExec: Exec = (cmd, cwd) => run(cmd, { cwd });

/** What a PR button acts on: the repo worktree and its PR, plus every PR of its stack (just itself when unstacked). */
export interface PrTarget {
  dir: string;
  number: number;
  /** Every PR of the stack the PR belongs to, bottom first; empty when it is not stacked. */
  stack: number[];
  /** `owner/name` when there is no worktree to read it from (the @prs panel): every `gh` call then names the repo. */
  repo?: string;
  /** The head commit the user saw: a merge or auto-merge is refused when the branch has moved past it. */
  head?: string;
}

/** `gh pr <args>` for the target's PR, naming the repo when the target has one. */
const prCmd = (t: PrTarget, ...args: string[]): string[] => ["gh", "pr", ...args, ...(t.repo ? ["-R", t.repo] : [])];

/** What `gh pr merge` says when the method it was given is not allowed on the repo. */
const METHOD_REFUSED = /(merge commits?|squash(?: merges?)?|rebase(?: merges?)?).*(not allowed|disabled)|not allowed/i;

const failure = (r: RunResult) => r.stderr.split("\n")[0] || r.stdout.split("\n")[0] || `exit ${r.code}`;

/**
 * Turn a PR, or every PR of its stack, to ready for review (`ready`) or back to draft.
 * Returns the message to show: what happened or the first error line.
 */
export function setReady(target: PrTarget, ready: boolean, exec: Exec = defaultExec): string {
  const prs = target.stack.length ? target.stack : [target.number];

  for (const n of prs) {
    const r = exec(prCmd(target, "ready", ...(ready ? [] : ["--undo"]), String(n)), target.dir);

    if (!r.ok) return `PR #${n}: ${failure(r)}`;
  }

  const what = prs.length > 1 ? `${prs.length} PRs` : `PR #${prs[0]}`;

  return `${what} ${ready ? "ready for review" : "back to draft"}`;
}

/** The merge flag for the first method the repo allows: squash, then merge commit, then rebase. */
export function mergeFlag(allowed: { squashMergeAllowed?: boolean; mergeCommitAllowed?: boolean; rebaseMergeAllowed?: boolean }): string | undefined {
  if (allowed.squashMergeAllowed) return "--squash";

  if (allowed.mergeCommitAllowed) return "--merge";

  if (allowed.rebaseMergeAllowed) return "--rebase";

  return undefined;
}

/**
 * `gh pr merge` with the method the repo allows, plus `extra` flags. The repo's settings change rarely: one read per TTL for every
 * workspace of the repo. Returns the first error line, or undefined on success.
 */
function mergeCall(target: PrTarget, extra: string[], exec: Exec, repoSlug: (dir: string) => string | undefined): string | undefined {
  const slug = target.repo ?? repoSlug(target.dir);

  const read = () => {
    const info = exec(["gh", "repo", "view", ...(target.repo ? [target.repo] : []), "--json", "squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed"], target.dir);

    return info.ok ? info.stdout : undefined;
  };

  const key = `gh:repo:${slug}:merge-settings`;

  const flagFrom = (settings: string | undefined): string | undefined => {
    try {
      return settings === undefined ? undefined : mergeFlag(JSON.parse(settings));
    } catch {
      return undefined;
    }
  };

  const flag = flagFrom(slug ? cachedValue(key, MERGE_SETTINGS_TTL_MS, read) : read());

  if (!flag) return "could not tell which merge method the repo allows";
  const merge = (f: string) => exec(prCmd(target, "merge", String(target.number), f, ...(target.head ? ["--match-head-commit", target.head] : []), ...extra), target.dir);
  let r = merge(flag);

  if (!r.ok && slug && METHOD_REFUSED.test(r.stderr + r.stdout)) {
    // GitHub refused the method itself, so the cached settings may be out of date (an admin turned one off): read them again and retry once with a different method.
    // Any other refusal (failing checks, a conflict, branch protection) says nothing about the settings, so it costs no extra call.
    const fresh = flagFrom(cachedValue(key, 0, read));

    if (fresh && fresh !== flag) r = merge(fresh);
  }

  return r.ok ? undefined : failure(r);
}

/**
 * Merge the PR, or the whole stack when it has one (GitHub's atomic stack merge; it refuses unless every layer can merge).
 * The branch is left alone: workspaces hold claims on it.
 */
export function mergePr(target: PrTarget, exec: Exec = defaultExec, repoSlug: (dir: string) => string | undefined = slugOfDir): string {
  if (target.stack.length > 1) {
    const r = exec(["gh", "stack", "merge", "--yes"], target.dir);

    return r.ok ? `merged a stack of ${target.stack.length} PRs` : `stack merge failed: ${failure(r)}`;
  }

  const error = mergeCall(target, [], exec, repoSlug);

  return error === undefined ? `merged PR #${target.number}` : `PR #${target.number}: ${error}`;
}

/** Turn auto-merge on (the PR merges itself once its requirements pass) or off. */
export function setAutoMerge(target: PrTarget, on: boolean, exec: Exec = defaultExec, repoSlug: (dir: string) => string | undefined = slugOfDir): string {
  if (!on) {
    const r = exec(prCmd(target, "merge", String(target.number), "--disable-auto"), target.dir);

    return r.ok ? `PR #${target.number}: auto-merge off` : `PR #${target.number}: ${failure(r)}`;
  }

  const error = mergeCall(target, ["--auto"], exec, repoSlug);

  return error === undefined ? `PR #${target.number}: auto-merge on` : `PR #${target.number}: ${error}`;
}

/** Merge the base branch into the PR's (GitHub's "Update branch"). It cannot resolve a conflict. */
export function updateBranch(target: PrTarget, exec: Exec = defaultExec): string {
  const r = exec(prCmd(target, "update-branch", String(target.number)), target.dir);

  return r.ok ? `PR #${target.number}: branch updated` : `PR #${target.number}: ${failure(r)}`;
}

/** Workflow run conclusions a rerun of the failed jobs can fix. */
const RERUNNABLE = new Set(["failure", "timed_out", "startup_failure"]);

/** Rerun the failed jobs of every failed workflow run on the PR's head commit. Needs `target.repo` and the head `sha`. */
export function rerunFailed(target: PrTarget, sha: string, exec: Exec = defaultExec): string {
  if (!target.repo) return `PR #${target.number}: no repo to rerun in`;
  const list = exec(["gh", "run", "list", "-R", target.repo, "--commit", sha, "--json", "databaseId,conclusion", "--limit", "30"], target.dir);

  if (!list.ok) return `PR #${target.number}: ${failure(list)}`;
  let ids: number[];

  try {
    const runs: { databaseId?: number; conclusion?: string }[] = JSON.parse(list.stdout);
    ids = runs.flatMap((r) => (RERUNNABLE.has(r.conclusion ?? "") && r.databaseId !== undefined ? [r.databaseId] : []));
  } catch {
    return `PR #${target.number}: could not read the workflow runs`;
  }

  if (!ids.length) return `PR #${target.number}: no failed workflow run to rerun`;

  for (const id of ids) {
    const r = exec(["gh", "run", "rerun", String(id), "--failed", "-R", target.repo], target.dir);

    if (!r.ok) return `PR #${target.number}: ${failure(r)}`;
  }

  return `PR #${target.number}: rerunning ${ids.length} failed run${ids.length === 1 ? "" : "s"}`;
}
