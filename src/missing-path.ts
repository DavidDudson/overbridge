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
  /** The folder exists and holds a file with a close name. */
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

export const realFs: PathFs = {
  exists: existsSync,
  list: (p) => {
    try {
      return readdirSync(p);
    } catch {
      return [];
    }
  },
};

/** How many names a hint lists. */
const LISTED = 8;

/** The most trailing path segments tried under a repo. */
const SUFFIXES = 6;

function distance(a: string, b: string): number {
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
  let best: { entry: string; d: number } | undefined;

  for (const entry of entries) {
    const d = entry.toLowerCase() === lower ? 0 : distance(lower, entry.toLowerCase());

    if (d <= limit && (!best || d < best.d)) best = { entry, d };
  }

  return best?.entry;
}

const inside = (p: string, dir: string) => p === dir || p.startsWith(dir.endsWith(sep) ? dir : dir + sep);

/** The same trailing segments under a repo worktree: a path typed for the wrong checkout or with a stray prefix. */
function underRepos(abs: string, repos: readonly string[], fs: PathFs): string | undefined {
  const parts = abs.split(sep).filter(Boolean);

  for (let n = Math.min(parts.length, SUFFIXES); n >= 1; n--) {
    const tail = parts.slice(parts.length - n);

    for (const repo of repos) {
      const candidate = join(repo, ...tail);

      if (fs.exists(candidate)) return candidate;
    }
  }

  return undefined;
}

/** The cause and a hint for a missing `path`, or undefined when it exists. */
export function missingPath(path: string, scope: PathScope, fs: PathFs = realFs): Missing | undefined {
  if (path === "" || fs.exists(isAbsolute(path) ? path : resolve(scope.cwd, path))) return undefined;

  const abs = resolve(scope.cwd, path);
  const relative = !isAbsolute(path);

  if (relative) {
    for (const base of [...scope.repos, ...scope.roots]) {
      const candidate = resolve(base, path);

      if (fs.exists(candidate)) return { cause: Cause.Relative, hint: `Relative path \`${path}\` is read from ${scope.cwd}; it exists at ${candidate}. Pass absolute paths.` };
    }
  }

  const found = underRepos(abs, scope.repos, fs);
  const outside = !scope.roots.some((r) => inside(abs, r));
  const lead = relative ? Cause.Relative : outside ? Cause.Outside : undefined;

  if (found) return { cause: lead ?? Cause.Near, hint: `${abs} does not exist; ${found} does.` };

  // walk up to the folder that exists
  let dir = dirname(abs);

  while (dir !== dirname(dir) && !fs.exists(dir)) dir = dirname(dir);
  const entries = fs.list(dir);
  const shown = entries.slice(0, LISTED).join(", ") + (entries.length > LISTED ? ", ..." : "");
  const scopeNote = outside ? ` It is outside the workspace (${scope.roots[0]}); reads there are refused.` : "";

  if (dir !== dirname(abs)) return { cause: lead ?? Cause.NoDir, hint: `${abs} does not exist; nearest folder that does is ${dir} (holds: ${shown || "nothing"}).${scopeNote}` };

  const close = nearest(basename(abs), entries);

  if (close) return { cause: lead ?? Cause.Near, hint: `${abs} does not exist; did you mean ${join(dir, close)}?${scopeNote}` };

  return { cause: lead ?? Cause.Gone, hint: `${abs} does not exist; ${dir} holds: ${shown || "nothing"}.${scopeNote}` };
}

/** The scope of workspace `ws`, with `cwd` as the call's working folder (the workspace folder when Claude sent none). */
export function scopeFor(ws: string, cwd: string | undefined, fs: PathFs = realFs): PathScope {
  const dir = wsDir(ws);
  const repos = fs.list(dir).filter((n) => !n.startsWith(".") && fs.exists(join(dir, n, ".git"))).map((n) => join(dir, n));

  return { cwd: cwd || dir, roots: [dir, wsTmpPath(ws)], repos };
}

/** The missing file of a failed `Read` payload, or undefined for any other call or a file that is there. */
export function missingRead(tool: string | undefined, input: JsonObject | undefined, scope: () => PathScope, fs: PathFs = realFs): Missing | undefined {
  const path = tool === "Read" ? stringField(input ?? {}, "file_path") : undefined;

  return path === undefined ? undefined : missingPath(path, scope(), fs);
}
