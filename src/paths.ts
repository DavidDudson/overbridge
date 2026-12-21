import { existsSync, lstatSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

/** A `bun build --compile` binary keeps its bundled code in a virtual `/$bunfs/` file system, which shows in `import.meta.url`. */
const isCompiled = (url: string): boolean => url.includes("/$bunfs/");

/** The folder above `dir`, or `dir` itself, that holds the plugin marketplace: where a release tarball puts `bin/` beside `plugin/`. */
const marketplaceRoot = (dir: string): string | undefined => {
  for (let at = dir; ; at = dirname(at)) {
    if (existsSync(join(at, ".claude-plugin", "marketplace.json"))) return at;

    if (at === dirname(at)) return undefined;
  }
};

/**
 * The installed overbridge package: the folder holding `plugin/` and `.claude-plugin/` (and `src/` when run from source).
 * `OVERBRIDGE_PACKAGE` wins. A compiled binary has no source folder, so it looks upward from the binary.
 */
export const packageRoot = (moduleUrl: string = import.meta.url, execPath: string = process.execPath): string => {
  const fromEnv = envVar("PACKAGE");

  if (fromEnv) return fromEnv;

  const here = fileURLToPath(new URL("..", moduleUrl)).replace(/\/$/, "");

  if (!isCompiled(moduleUrl)) return here;

  let binary = execPath;

  try {
    binary = realpathSync(execPath);
  } catch {
    // a path that cannot be resolved is searched as given
  }

  return marketplaceRoot(dirname(binary)) ?? here;
};

/** `OVERBRIDGE_<name>`. */
export const envVar = (name: "ROOT" | "NAME" | "SELF" | "SESSION" | "PACKAGE"): string | undefined => process.env[`OVERBRIDGE_${name}`];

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
/** State dir. */
export const metaDir = (): string => join(root(), ".overbridge");

/** Workspace `ws`'s scratch folder in the meta dir: the agent's `TMPDIR`, which the guard lets it read and write. */
export const wsTmpPath = (ws: string): string => join(root(), ".overbridge", "tmp", ws);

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
function workspaceOf(dir: string): string | undefined {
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
