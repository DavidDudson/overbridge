import { existsSync, lstatSync, mkdirSync, realpathSync, renameSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

export const NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;

/** The installed overbridge package: the folder holding `src/`, `plugin/` and `.claude-plugin/`. */
export const packageRoot = () => fileURLToPath(new URL("..", import.meta.url)).replace(/\/$/, "");

let quietLegacy = false;
const warned = new Set<string>();

/** Silence legacy-env warnings, for the guard hook that runs on every tool call. */
export const silenceLegacyWarnings = () => {
  quietLegacy = true;
};

/** `OVERBRIDGE_<name>`, falling back to the pre-rename `WS_<name>` with a one-time warning. */
export function envVar(name: "ROOT" | "NAME" | "SELF" | "SESSION"): string | undefined {
  const current = process.env[`OVERBRIDGE_${name}`];

  if (current !== undefined) return current;
  const legacy = process.env[`WS_${name}`];

  if (legacy !== undefined && !quietLegacy && !warned.has(name)) {
    warned.add(name);
    console.error(`overbridge: WS_${name} is deprecated, use OVERBRIDGE_${name}`);
  }

  return legacy;
}

/** The multiplexer session `up` creates and `go` targets from outside it: `$OVERBRIDGE_SESSION`, else `workspaces`. */
export const sessionName = () => envVar("SESSION") ?? "workspaces";

/**
 * The workspaces root, with symlinks resolved once it exists. `process.cwd()` and the guard's paths are
 * real paths, so an unresolved root (macOS `/var` → `/private/var`, a symlinked `~/workspaces`) would
 * place every workspace outside it.
 */
export function root(): string {
  const dir = resolve(envVar("ROOT") ?? join(homedir(), "workspaces"));

  try {
    return realpathSync(dir);
  } catch {
    return dir;
  }
}

/** A directory from the root config: absolute, `~/`-relative, or relative to the root. */
export const expandRootDir = (d: string, home = homedir()): string => (d === "~" || d.startsWith("~/") ? join(home, d.slice(1)) : isAbsolute(d) ? d : resolve(root(), d));

/** State dir. Renames the pre-rename `.ws` dir in place the first time it is seen. */
export function metaDir(): string {
  const dir = join(root(), ".overbridge");
  const legacy = join(root(), ".ws");

  if (!existsSync(dir) && existsSync(legacy)) renameSync(legacy, dir);

  return dir;
}

/** Workspace `ws`'s scratch folder in the meta dir: the agent's `TMPDIR`, which the guard lets it read and write. */
export const wsTmpPath = (ws: string): string => join(root(), ".overbridge", "tmp", ws);

/** `wsTmpPath`, made private (0700) when it is missing. */
export function ensureWsTmp(ws: string): string {
  const dir = wsTmpPath(ws);
  mkdirSync(dir, { recursive: true, mode: 0o700 });

  return dir;
}

export function scratchEnv(ws: string) {
  const dir = ensureWsTmp(ws);

  return { TMPDIR: dir, CLAUDE_CODE_TMPDIR: dir };
}

/** Where a workspace agent's plan-mode plans go, relative to its start folder: Claude ignores a `plansDirectory` outside it. */
export const PLANS_DIR = ".overbridge-plans";

/** Where an orchestration tab's plan-mode plans go: it has no workspace folder, so they live in the meta dir. */
export const orchestrationPlansDir = () => join(metaDir(), "orchestration", "plans");
export const reposFile = () => join(root(), "repos.toml");
export const barePath = (repo: string) => join(root(), ".bare", `${repo}.git`);

/** `gh repo list` cache; outside OVERBRIDGE_ROOT so workspace Claudes may read it. */
export const ghReposCache = () =>
  join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "overbridge", "github-repos.json");

/** Resolved dev shell envs (`src/shell.ts`); outside OVERBRIDGE_ROOT like `ghReposCache`. */
export const shellCacheDir = () => join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "overbridge", "shell");

/** Set on an orchestration Claude (`src/orchestration.ts`) so the agent-state hook records its state under the tab name. */
export const ORCHESTRATION_ENV = "OVERBRIDGE_TAB";
export const wsDir =(ws: string) => join(root(), ws);
export const worktreePath = (ws: string, repo: string) => join(wsDir(ws), repo);

export function isInside(child: string, parent: string): boolean {
  const rel = relative(parent, child);

  return rel === "" || (!rel.startsWith("..") && !isAbsolute(rel));
}

/** What `realPath` returns for a path it cannot resolve: inside no folder, so no containment check passes it. */
export const UNRESOLVABLE = "/dev/null/unresolvable";

function isSymlink(p: string): boolean {
  try {
    return lstatSync(p).isSymbolicLink();
  } catch {
    return false;
  }
}

/**
 * `p` with every symlink resolved, for a path that may not exist yet: the deepest existing ancestor is resolved
 * and the missing tail re-appended. A dangling symlink on the way is `UNRESOLVABLE`, since where a write through it
 * lands is unknown.
 */
export function realPath(p: string): string {
  const tail: string[] = [];
  let cur = p;

  for (;;) {
    try {
      return join(realpathSync(cur), ...[...tail].reverse());
    } catch {
      if (isSymlink(cur)) {
        return UNRESOLVABLE;
      }
    }

    const parent = dirname(cur);

    if (parent === cur) {
      return UNRESOLVABLE;
    }

    tail.push(basename(cur));
    cur = parent;
  }
}

/** Workspace name containing `dir`, if any. */
export function workspaceOf(dir: string): string | undefined {
  const rel = relative(root(), resolve(dir));

  if (!rel || rel.startsWith("..") || isAbsolute(rel)) return;
  const first = rel.split(sep)[0]!;

  return first.startsWith(".") ? undefined : first;
}

/** Repo name of the worktree containing `dir` (`<root>/<ws>/<repo>/…`), if any. */
export function repoOf(dir: string): string | undefined {
  const rel = relative(root(), resolve(dir));

  if (!rel || rel.startsWith("..") || isAbsolute(rel)) return;
  const [ws, repo] = rel.split(sep);

  return ws && !ws.startsWith(".") && repo && !repo.startsWith(".") ? repo : undefined;
}

/**
 * The workspace this process is bound to. OVERBRIDGE_NAME (set for workspace Claude
 * sessions) wins over cwd so a bound Claude stays bound even after `cd`.
 */
export function currentWorkspace(cwd = process.cwd()): string | undefined {
  return envVar("NAME") || workspaceOf(cwd);
}

/** argv that re-invokes this CLI, for hooks and tmux panes. */
export function selfCommand(): string[] {
  if (envVar("SELF")) return envVar("SELF")!.split(" ");
  const script = process.argv[1];

  if (script && /\.[cm]?[jt]s$/.test(script)) return [process.execPath, script];

  return [process.execPath];
}
