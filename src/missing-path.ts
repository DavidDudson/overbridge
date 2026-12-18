import { existsSync, readdirSync } from "node:fs";
import { basename, dirname, isAbsolute, join, resolve, sep } from "node:path";
import { stringField, type JsonObject } from "./json";
import { wsDir, wsTmpPath } from "./paths";

/**
 * Why a `Read` of a missing file failed and where the file probably is. Pure over an injected `PathFs`; node builtins, `json.ts`
 * and `paths.ts` only, since the agent hook runs it. The cause is a fixed class, so history can count causes without keeping a path.
 */

export const Cause = {
  /** A relative path: the tool resolves it against its own cwd, which is not where the file is. */
  Relative: "relative",
  /** An absolute path outside the workspace and its scratch folder. */
  Outside: "outside workspace",
  /** Some folder on the way does not exist. */
  NoDir: "no directory",
  /** A file with a close name exists in the folder, or the same tail exists under a repo worktree. */
  Near: "near name",
  /** The folder exists and holds nothing close. */
  Gone: "gone",
} as const;

export type Cause = (typeof Cause)[keyof typeof Cause];

export interface Missing {
  cause: Cause;
  /** One line for the agent: the file's likely path, or what exists instead. */
  hint: string;
}

/** Where a path may be read from, and where a relative one may have been meant. */
export interface PathScope {
  cwd: string;
  /** The workspace folder and its scratch folder: what the guard lets a read touch. */
  roots: string[];
  /** The workspace's repo worktrees: a relative path is tried under each. */
  repos: string[];
}

export interface PathFs {
  exists: (p: string) => boolean;
  /** Entry names of a folder; empty when it cannot be read. */
  list: (p: string) => string[];
}

const realFs: PathFs = {
  exists: existsSync,
  list: (p) => {
    try {
      return readdirSync(p);
    } catch {
      return [];
    }
  },
};

/** The most names a hint lists. */
const MAX_LISTED_NAMES = 8;

/** The most folder entries compared for a close name, so a huge folder costs little. */
const MAX_SCANNED = 500;

/** The most trailing path segments tried under a repo. */
const MAX_TAIL_SEGMENTS = 6;

function editDistance(a: string, b: string): number {
  let prev = Array.from({ length: b.length + 1 }, (_, i) => i);

  for (let i = 1; i <= a.length; i++) {
    const row = [i];

    for (let j = 1; j <= b.length; j++) row.push(Math.min(prev[j]! + 1, row[j - 1]! + 1, prev[j - 1]! + (a[i - 1] === b[j - 1] ? 0 : 1)));
    prev = row;
  }

  return prev[b.length]!;
}

/** The entry closest to `name` (case aside, or one edit per three letters), if any is close. */
export function nearest(name: string, entries: readonly string[]): string | undefined {
  const lower = name.toLowerCase();
  const limit = Math.max(2, Math.floor(name.length / 3));
  let best: { entry: string; edits: number } | undefined;

  for (const entry of entries) {
    const edits = entry.toLowerCase() === lower ? 0 : editDistance(lower, entry.toLowerCase());

    if (edits <= limit && (!best || edits < best.edits)) best = { entry, edits };
  }

  return best?.entry;
}

const inside = (p: string, dir: string) => p === dir || p.startsWith(dir.endsWith(sep) ? dir : dir + sep);

/** The same trailing segments under a repo worktree: a path typed for the wrong checkout or with a stray prefix. */
function underRepos(abs: string, repos: readonly string[], fs: PathFs): string | undefined {
  const parts = abs.split(sep).filter(Boolean);

  // at least two segments: a bare file name would match any file of that name at a repo root
  for (let n = Math.min(parts.length, MAX_TAIL_SEGMENTS); n >= 2; n--) {
    const tail = parts.slice(parts.length - n);

    for (const repo of repos) {
      const candidate = join(repo, ...tail);

      if (fs.exists(candidate)) return candidate;
    }
  }

  return undefined;
}

/** A relative `path` that exists under a repo or root instead of the call's folder. */
function relativeElsewhere(path: string, scope: PathScope, fs: PathFs): Missing | undefined {
  for (const base of [...scope.repos, ...scope.roots]) {
    const candidate = resolve(base, path);

    if (fs.exists(candidate)) return { cause: Cause.Relative, hint: `Relative path \`${path}\` is read from ${scope.cwd}; it exists at ${candidate}. Pass absolute paths.` };
  }

  return undefined;
}

/** The hint for an `abs` whose nearest existing folder is listed, `cause` overriding the cause it would have. */
function nearestListing(abs: string, cause: Missing["cause"] | undefined, fs: PathFs): Missing {
  // walk up to the folder that exists
  let dir = dirname(abs);

  while (dir !== dirname(dir) && !fs.exists(dir)) dir = dirname(dir);
  const entries = fs.list(dir);
  const shown = entries.slice(0, MAX_LISTED_NAMES).join(", ") + (entries.length > MAX_LISTED_NAMES ? ", ..." : "");

  if (dir !== dirname(abs)) return { cause: cause ?? Cause.NoDir, hint: `Not found; nearest folder that does is ${dir} (holds: ${shown || "nothing"}).` };

  const close = nearest(basename(abs), entries.slice(0, MAX_SCANNED));

  if (close) return { cause: cause ?? Cause.Near, hint: `Not found; did you mean ${join(dir, close)}?` };

  return { cause: cause ?? Cause.Gone, hint: `Not found; ${dir} holds: ${shown || "nothing"}.` };
}

/** The cause and a hint for a missing `path`, or undefined when it exists. */
export function missingPath(path: string, scope: PathScope, fs: PathFs = realFs): Missing | undefined {
  if (path === "" || fs.exists(isAbsolute(path) ? path : resolve(scope.cwd, path))) return undefined;

  const abs = resolve(scope.cwd, path);
  const relative = !isAbsolute(path);

  const elsewhere = relative ? relativeElsewhere(path, scope, fs) : undefined;

  if (elsewhere) return elsewhere;

  const found = underRepos(abs, scope.repos, fs);
  const outside = !scope.roots.some((r) => inside(abs, r));
  // a relative or outside path keeps that cause even when a nearer match is found
  const forcedCause = relative ? Cause.Relative : outside ? Cause.Outside : undefined;

  if (found) return { cause: forcedCause ?? Cause.Near, hint: `Not found; ${found} exists.` };

  // the guard refuses reads here: do not list a folder the agent may not read
  if (outside) return { cause: forcedCause ?? Cause.Outside, hint: `${abs} does not exist and is outside the workspace (${scope.roots[0]}); reads there are refused. Use a path inside the workspace.` };

  return nearestListing(abs, forcedCause, fs);
}

/** The scope of workspace `ws`, with `cwd` as the call's working folder (the workspace folder when Claude sent none). */
export function scopeFor(ws: string, cwd: string | undefined, fs: PathFs = realFs): PathScope {
  const dir = wsDir(ws);
  const repos = fs.list(dir).filter((n) => !n.startsWith(".") && fs.exists(join(dir, n, ".git"))).map((n) => join(dir, n));

  return { cwd: cwd || dir, roots: [dir, wsTmpPath(ws)], repos };
}

/** Whether a failure text says a file is missing: the one test the hint and the history class share. */
export const isNotFoundError = (error: string | undefined): boolean => /not found|does not exist|no such file|ENOENT/i.test(error ?? "");

/** The missing file of a failed `Read` payload, or undefined for any other call or a file that is there. */
export function missingRead(tool: string | undefined, input: JsonObject | undefined, scope: () => PathScope, fs: PathFs = realFs): Missing | undefined {
  const path = tool === "Read" ? stringField(input ?? {}, "file_path") : undefined;

  return path === undefined ? undefined : missingPath(path, scope(), fs);
}
