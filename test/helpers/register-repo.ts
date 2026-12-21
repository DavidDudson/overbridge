import { appendFileSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { root } from "../../src/paths";

const reposFile = () => join(root(), "repos.toml");
const barePath = (repo: string) => join(root(), ".bare", `${repo}.git`);

/** Run a command, failing with its stderr on a non-zero exit; returns trimmed stdout. */
function must(cmd: string[]): string {
  const r = Bun.spawnSync({ cmd });
  const out = r.stdout.toString().trim();

  if (r.exitCode !== 0) throw new Error(`\`${cmd.join(" ")}\` failed:\n${r.stderr.toString() || out}`);

  return out;
}

const HEADER = "# overbridge repo registry. Add with `overbridge repo add <name> <url>`.\n";

/** Write the registry file when it is missing, as `overbridge init` does. */
function initReposFile() {
  if (!existsSync(reposFile())) writeFileSync(reposFile(), HEADER);
}

/** Append the `[repos.<name>]` block `overbridge repo add` writes; JSON string literals are valid TOML basic strings. */
function appendRepo(spec: { name: string; url: string; defaultBranch?: string }) {
  initReposFile();
  const branch = spec.defaultBranch ? `default_branch = ${JSON.stringify(spec.defaultBranch)}\n` : "";

  appendFileSync(reposFile(), `\n[repos.${spec.name}]\nurl = ${JSON.stringify(spec.url)}\n${branch}`);
}

/** Run `fn` with `OVERBRIDGE_ROOT` set to `root` (the library functions read the root from the environment). */
function inRoot<T>(root: string | undefined, fn: () => T): T {
  if (root === undefined) return fn();
  const before = process.env.OVERBRIDGE_ROOT;

  process.env.OVERBRIDGE_ROOT = root;

  try {
    return fn();
  } finally {
    if (before === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = before;
  }
}

/** Make the root as `overbridge init` does (that command is Rust now): its `.bare` and meta folders and the `repos.toml` header. */
export function initRoot(root: string) {
  for (const dir of [root, join(root, ".bare"), join(root, ".overbridge")]) mkdirSync(dir, { recursive: true });
  inRoot(root, initReposFile);
}

/** Register `name` at `url` as `overbridge repo add` does (that command is Rust now): a bare clone and a `repos.toml` block. */
export function registerRepo(name: string, url: string, branch?: string, root?: string) {
  inRoot(root, () => {
    const spec = { name, url, defaultBranch: branch };
    const bare = barePath(name);

    must(["git", "clone", "--bare", url, bare]);
    must(["git", "-C", bare, "config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
    must(["git", "-C", bare, "fetch", "origin", "--prune", "--quiet"]);
    // as `repo add` does: only the default branch stays local, the rest are tracked through refs/remotes/origin
    const head = must(["git", "-C", bare, "symbolic-ref", "--short", "HEAD"]).trim();
    const heads = must(["git", "-C", bare, "for-each-ref", "--format=%(refname:short)", "refs/heads"]);

    for (const name of heads.split("\n").filter(Boolean)) {
      if (name !== (branch ?? head)) must(["git", "-C", bare, "branch", "-D", name]);
    }

    appendRepo(spec);
  });
}
