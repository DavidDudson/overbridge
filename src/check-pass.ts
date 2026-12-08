import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isRecord, isString } from "./util";

/**
 * Which worktree tree each `overbridge check` command last passed on, in `<meta>/check-passes.json`. A check that already
 * passed on exactly this content (`worktreeTree`: HEAD plus every change, untracked files included) has nothing new to
 * say, so `overbridge check` answers it from here instead of queueing the run again. `--force` runs it anyway.
 *
 * A command with `check-inputs` globs is stamped by the content of just the files they match (`inputsStamp`), so an edit
 * elsewhere in the tree does not rerun it. The stamp is stored where the tree would be, under an `inputs:` prefix.
 */

export interface Pass {
  tree: string;
  atMs: number;
}

export type PassStore = Readonly<Record<string, Pass>>;

/** Commands remembered: enough for every repo's usual set, few enough to stay one small file. */
export const KEPT_PASSES = 500;

export const passesFile = (meta: string) => join(meta, "check-passes.json");

const isPass = (v: unknown): v is Pass => isRecord(v) && isString(v.tree) && Number.isFinite(v.atMs);

/** The store in `meta`; empty when missing or unreadable, since a lost pass only costs a rerun. */
export function readPasses(meta: string): PassStore {
  try {
    const parsed: unknown = JSON.parse(readFileSync(passesFile(meta), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).flatMap(([k, v]): [string, Pass][] => (isPass(v) ? [[k, v]] : []))) : {};
  } catch {
    return {};
  }
}

/** What `inputsStamp` reads: the repo's tracked and untracked (not ignored) paths, and one file's bytes (undefined when gone). */
export interface InputsDeps {
  list(): string[];
  read(path: string): Uint8Array | undefined;
}

/**
 * The stamp of the files `globs` match: a digest of the globs, then each matching path with its content digest, in path order.
 * Undefined when nothing matches, since a misspelt glob would otherwise reuse a pass forever. `salt` goes into the digest: the pass store
 * is shared by every workspace, and a command's effect (an install) lives in its own worktree, so the worktree path is the salt.
 */
export function inputsStamp(globs: readonly string[], deps: InputsDeps, salt = ""): string | undefined {
  // a leading `./` never matches a git path
  const matchers = globs.map((g) => new Bun.Glob(g.replace(/^(?:\.\/)+/, "")));

  const paths = deps
    .list()
    .filter((p) => matchers.some((m) => m.match(p)))
    .sort();

  const hash = createHash("sha256").update(JSON.stringify([salt, globs]));
  let found = 0;

  for (const path of paths) {
    const bytes = deps.read(path);

    if (bytes === undefined) continue;

    found++;

    hash.update(`\0${path}\0`).update(createHash("sha256").update(bytes).digest());
  }

  return found === 0 ? undefined : `inputs:${hash.digest("hex")}`;
}

/** The largest `git ls-files` listing read; a bigger one gives no stamp, so no reuse. */
const LS_FILES_MAX_BYTES = 256 * 1024 * 1024;

/** `inputsStamp` over a real worktree. A failed `git ls-files` gives undefined (no reuse). */
export function worktreeInputsStamp(dir: string, globs: readonly string[]): string | undefined {
  try {
    const out = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: dir, encoding: "utf8", maxBuffer: LS_FILES_MAX_BYTES });

    return inputsStamp(
      globs,
      {
      list: () => [...new Set(out.split("\0").filter(Boolean))],
      read: (p) => {
        try {
          return readFileSync(join(dir, p));
        } catch {
          return undefined;
        }
      },
      },
      dir,
    );
  } catch {
    return undefined;
  }
}

/** Whether a command may read a git ref (`--changed`, `--base`, `--since`, `--related`, an `origin/` word); one definition for the gate and `refsIn`. */
export const READS_A_REF = /\borigin\/|--(?:changed|base|since|related)\b|=origin\b/;

/** The git refs a command names: `origin/x` words and the value of `--changed`, `--base` or `--since` (`=` or a space). Empty for none. */
export function refsIn(command: string): string[] {
  const words = command.split(/\s+/).map((w) => w.replace(/^['"]|['"]$/g, ""));
  const refs = new Set<string>();

  words.forEach((w, i) => {
    const flag = /^--(?:changed|base|since)(?:=(.*))?$/.exec(w);

    if (flag) {
      const value = (flag[1] ?? words[i + 1])?.replace(/^['"]|['"]$/g, "");

      if (value && !value.startsWith("-")) refs.add(value);

      return;
    }

    const at = w.indexOf("origin/");

    if (at >= 0 && /^[\w./=-]*$/.test(w)) refs.add(w.slice(at));
  });

  return [...refs].sort();
}

/**
 * The stamp of a command that names git refs: `tree` plus what each ref resolves to, so a moved ref (a fetch) is another stamp.
 * Undefined, so no reuse, when the command names no ref (a ref flag with no ref) or a ref does not resolve. Call it only for a command matching `READS_A_REF`.
 */
export function refStamp(tree: string, command: string, resolve: (ref: string) => string | undefined): string | undefined {
  const refs = refsIn(command);

  if (refs.length === 0) return undefined;

  const shas: string[] = [];

  for (const ref of refs) {
    const sha = resolve(ref);

    if (sha === undefined) return undefined;
    shas.push(`${ref}=${sha}`);
  }

  return `${tree}+refs:${createHash("sha256").update(JSON.stringify(shas)).digest("hex")}`;
}

/** The commit `ref` names in `dir`; undefined when it does not resolve. */
export function resolveRef(dir: string, ref: string): string | undefined {
  try {
    return execFileSync("git", ["-C", dir, "rev-parse", "--verify", "--quiet", `${ref}^{commit}`], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim() || undefined;
  } catch {
    return undefined;
  }
}

/** The store key: repo, execution directory and a digest of the complete command (never the raw command, and never truncated). */
export const passKey = (repo: string, dir: string, command: string): string => createHash("sha256").update(JSON.stringify([repo, dir, command])).digest("hex");

/** Whether a run that started on tree `before` may record a pass: it passed and the worktree did not change under it. */
export const shouldRecord = (code: number, before: string | undefined, after: string | undefined): boolean => code === 0 && before !== undefined && after === before;

/** Whether exactly `command` in `repo`, run from repo-relative `dir`, last passed on `tree`. */
export const passedOn = (store: PassStore, repo: string, command: string, tree: string, dir = ""): boolean => store[passKey(repo, dir, command)]?.tree === tree;

/** `store` with `command`'s pass on `tree` recorded, the oldest dropped past `KEPT_PASSES`. */
export function withPass(store: PassStore, repo: string, command: string, tree: string, atMs: number, dir = ""): PassStore {
  const key = passKey(repo, dir, command);

  return Object.fromEntries([...Object.entries(store).filter(([k]) => k !== key), [key, { tree, atMs }] as const].slice(-KEPT_PASSES));
}

/** Record a pass. Two checks ending together can drop one entry, which only costs a rerun. Never throws. */
export function recordPass(meta: string, repo: string, command: string, tree: string, atMs = Date.now(), dir = "") {
  try {
    const tmp = `${passesFile(meta)}.${process.pid}.tmp`;
    writeFileSync(tmp, JSON.stringify(withPass(readPasses(meta), repo, command, tree, atMs, dir)) + "\n");
    renameSync(tmp, passesFile(meta));
  } catch {
    // best effort
  }
}
