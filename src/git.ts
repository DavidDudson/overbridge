import { appendFileSync, existsSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { RepoSpec } from "./config";
import { barePath } from "./paths";
import { fail, log, must, run } from "./util";

/** Clone `spec` as a bare repo with a normal remote-tracking refspec. No-op if present. */
export function ensureBare(spec: RepoSpec): string {
  const bare = barePath(spec.name);

  if (existsSync(bare)) return bare;
  mkdirSync(dirname(bare), { recursive: true });
  log(`cloning ${spec.url} → ${bare}`);
  must(["git", "clone", "--bare", spec.url, bare]);
  // Bare clones map remote heads straight onto local heads; switch to
  // refs/remotes/origin/* so worktrees can track remote branches normally.
  must(["git", "-C", bare, "config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
  must(["git", "-C", bare, "fetch", "origin", "--prune", "--quiet"]);
  const def = defaultBranch(spec);
  const heads = must(["git", "-C", bare, "for-each-ref", "--format=%(refname:short)", "refs/heads"]);

  for (const b of heads.split("\n").filter(Boolean)) {
    if (b !== def) must(["git", "-C", bare, "branch", "-D", b]);
  }

  return bare;
}

export function defaultBranch(spec: RepoSpec): string {
  if (spec.defaultBranch) return spec.defaultBranch;

  return must(["git", "-C", barePath(spec.name), "symbolic-ref", "--short", "HEAD"]);
}

export function fetch(spec: RepoSpec) {
  must(["git", "-C", ensureBare(spec), "fetch", "origin", "--prune", "--quiet"]);
}

/** A fetch this process made stays fresh this long (short, so a long-lived process never trusts old refs), so one `start` (fetch, add the worktree, check out) fetches once. */
export const FETCH_REUSE_MS = 10_000;

const fetchedAt = new Map<string, number>();

/** `fetch`, unless this process fetched `spec` within `FETCH_REUSE_MS`. Each fetch is a network round trip of seconds. */
export function fetchOnce(spec: RepoSpec, now: () => number = Date.now, doFetch: (spec: RepoSpec) => void = fetch) {
  const last = fetchedAt.get(spec.name);

  if (last !== undefined && now() - last < FETCH_REUSE_MS) return;
  doFetch(spec);
  fetchedAt.set(spec.name, now());
}

export function addWorktree(spec: RepoSpec, path: string) {
  const bare = ensureBare(spec);
  fetchOnce(spec);
  must(["git", "-C", bare, "worktree", "add", "--quiet", "--detach", path, `origin/${defaultBranch(spec)}`]);
}

export function removeWorktree(spec: RepoSpec, path: string, force: boolean) {
  const bare = barePath(spec.name);

  if (!existsSync(bare)) return;

  if (existsSync(path)) must(["git", "-C", bare, "worktree", "remove", ...(force ? ["--force"] : []), path]);
  must(["git", "-C", bare, "worktree", "prune"]);
}

/**
 * Add `pattern` to the info/exclude every worktree of `wt`'s repo shares. Idempotent; a no-op when `wt` is
 * not the root of a git worktree.
 */
export function excludeInRepo(wt: string, pattern: string) {
  // without its own .git, git would walk up and edit an enclosing repo's exclude
  if (!existsSync(join(wt, ".git"))) {
    return;
  }

  const r = run(["git", "-C", wt, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude"]);

  if (!r.ok) {
    return;
  }

  const file = r.stdout;
  const text = existsSync(file) ? readFileSync(file, "utf8") : "";

  if (text.split("\n").some((line) => line.trim() === pattern)) {
    return;
  }

  mkdirSync(dirname(file), { recursive: true });
  appendFileSync(file, `${text === "" || text.endsWith("\n") ? "" : "\n"}${pattern}\n`);
}

const hasRef = (wt: string, ref: string) => run(["git", "-C", wt, "show-ref", "--verify", "--quiet", ref]).ok;

export function validateBranch(name: string) {
  if (!run(["git", "check-ref-format", "--branch", name]).ok) fail(`invalid branch name '${name}'`);
}

/** Switch worktree to `branch`: local if it exists, else track origin, else create from `base`. */
export function switchTo(wt: string, branch: string, base: string) {
  if (hasRef(wt, `refs/heads/${branch}`)) must(["git", "-C", wt, "switch", branch]);
  else if (hasRef(wt, `refs/remotes/origin/${branch}`))
    must(["git", "-C", wt, "switch", "-c", branch, "--track", `origin/${branch}`]);
  else must(["git", "-C", wt, "switch", "--no-track", "-c", branch, base]);
}

/** Checked-out branch; undefined when detached or missing. */
export function currentBranch(wt: string): string | undefined {
  return (existsSync(wt) && run(["git", "-C", wt, "branch", "--show-current"]).stdout) || undefined;
}

export function head(wt: string): string {
  if (!existsSync(wt)) return "(missing)";

  return currentBranch(wt) || `detached@${run(["git", "-C", wt, "rev-parse", "--short", "HEAD"]).stdout}`;
}

/** The full commit id HEAD points at; undefined when the worktree is missing or git fails. */
export function headSha(wt: string): string | undefined {
  if (!existsSync(wt)) {
    return undefined;
  }

  const r = run(["git", "-C", wt, "rev-parse", "HEAD"]);

  return r.ok && r.stdout ? r.stdout : undefined;
}

/** When HEAD was committed, in ms; undefined when the worktree is missing or has no commits. */
export function headTimeMs(wt: string): number | undefined {
  if (!existsSync(wt)) return undefined;
  const r = run(["git", "-C", wt, "log", "-1", "--format=%ct"]);
  const secs = Number(r.stdout);

  return r.ok && r.stdout !== "" && Number.isFinite(secs) ? secs * 1000 : undefined;
}

export function isDirty(wt: string): boolean {
  return existsSync(wt) && run(["git", "-C", wt, "status", "--porcelain"]).stdout !== "";
}

/** The most paths `changedFiles` lists: a worktree with thousands of changes names the first of them. */
export const CHANGED_MAX = 50;

/**
 * `git status --porcelain` lines (`XY path`) cut to `max`, so a caller sees what changed without a second `git status`.
 * `run` trims its output, which would eat the leading space of an unstaged first entry (` M a`), so `--branch` puts a header line first and is dropped.
 * A failed git reads as no changes, as `isDirty` does.
 */
export function changedFiles(wt: string, max = CHANGED_MAX): string[] {
  if (!existsSync(wt)) return [];
  // -z: NUL-terminated, unquoted names, so `run`'s trim cannot eat a trailing space or no-break space of the last name
  const out = run(["git", "-C", wt, "status", "--porcelain", "--branch", "-z"]);

  if (!out.ok) return [];
  const records = out.stdout.split("\0").slice(1);
  const changed: string[] = [];

  for (let i = 0; i < records.length && changed.length < max; i++) {
    const rec = records[i]!;

    if (!rec) continue;
    changed.push(rec);

    // a rename or copy is followed by its source path as a record of its own
    if (/^[RC]|^.[RC]/.test(rec)) i++;
  }

  return changed;
}

/**
 * True when every commit on HEAD is already in `prHead` (a merged PR's head commit): HEAD is `prHead` or an ancestor of it. A commit past the PR head, even an empty one, is unsaved work.
 * A squash merge leaves no remote branch holding the commits, but the PR head may have moved past a local HEAD (a bot push, "update branch").
 * Fetches `prHead` from origin when the object is missing. Fails safe: any git error is false.
 */
export function containedInPrHead(wt: string, prHead: string): boolean {
  if (!existsSync(wt)) return true;

  if (!run(["git", "-C", wt, "cat-file", "-e", `${prHead}^{commit}`]).ok) {
    if (!run(["git", "-C", wt, "fetch", "--quiet", "origin", prHead]).ok) return false;
  }

  return run(["git", "-C", wt, "merge-base", "--is-ancestor", "HEAD", prHead]).ok;
}

/** True when a stash was made on one of `branches`; stashes live in the bare repo, so matching the branch keeps another workspace's stash from blocking this one. Fails safe: a git error counts as a stash. */
export function hasStash(wt: string, branches: readonly (string | undefined)[]): boolean {
  if (!existsSync(wt)) return false;
  const r = run(["git", "-C", wt, "stash", "list", "--format=%gs"]);

  if (!r.ok) return true;
  const names = [...branches, currentBranch(wt) ?? "(no branch)"].filter((b): b is string => !!b);

  return r.stdout.split("\n").some((line) => names.some((b) => line.startsWith(`On ${b}:`) || line.startsWith(`WIP on ${b}:`)));
}

/**
 * True when HEAD holds commits no remote branch has. Fails safe: a missing worktree is not
 * unpushed (nothing to lose), but any git error counts as unpushed.
 */
export function hasUnpushed(wt: string): boolean {
  if (!existsSync(wt)) return false;
  const r = run(["git", "-C", wt, "rev-list", "--count", "HEAD", "--not", "--remotes"]);

  return !r.ok || r.stdout !== "0";
}

/**
 * How many commits HEAD holds that `ref` lacks. Fails safe: undefined when the worktree is missing or git cannot
 * tell, so a caller never reads a failure as "nothing ahead".
 */
export function commitsPast(wt: string, ref: string): number | undefined {
  if (!existsSync(wt)) return undefined;
  const r = run(["git", "-C", wt, "rev-list", "--count", `${ref}..HEAD`]);

  return r.ok && /^\d+$/.test(r.stdout) ? Number(r.stdout) : undefined;
}

export type PrInfo = { number: number; url: string; headRefName: string; isCrossRepository: boolean };

/** Accepts `#123`, `pr:123`, or a PR URL. Returns the gh selector, or undefined if `ref` is a branch. */
export function parsePrRef(ref: string): string | undefined {
  const m = /^(?:#|pr:)(\d+)$/i.exec(ref);

  if (m) return m[1];

  if (/^https?:\/\/.+\/pull\/\d+/.test(ref)) return ref;
}

export function prInfo(wt: string, selector: string): PrInfo {
  return JSON.parse(must(["gh", "pr", "view", selector, "--json", "number,url,headRefName,isCrossRepository"], { cwd: wt }));
}

/** PR number for a branch, if one is open. */
export function prForBranch(wt: string, branch: string): number | undefined {
  const r = run(["gh", "pr", "view", branch, "--json", "number"], { cwd: wt });

  return r.ok ? JSON.parse(r.stdout).number : undefined;
}
