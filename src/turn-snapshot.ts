/**
 * The last turn's starting point. The agent hook calls `snapshotTurn` on every prompt: for each repo worktree in the
 * workspace it writes the tree (tracked and untracked, ignored files left out) to `<meta>/turn/<ws>.json`.
 * `overbridge diff --turn` then diffs that tree against the tree of the worktree now, so it shows what the turn changed
 * and nothing the user did before it. The tree is built in a throwaway index, so the repo's own index is never touched.
 * The hook imports this, so it imports node builtins and `paths.ts` only.
 */
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isJsonObject, isJsonString, numberField, objectField, parseJson } from "./json";
import { wsDir } from "./paths";

const GIT_TIMEOUT_MS = 10_000;

/** The hook holds the prompt while it runs, so repos together get about this long: no repo starts once it is spent (a repo already running may overrun it). */
export const SNAPSHOT_BUDGET_MS = 15_000;

/** Set to anything to stop the hook taking turn snapshots (the turn view then says no turn was recorded). */
export const NO_SNAPSHOT_ENV = "OVERBRIDGE_NO_TURN_SNAPSHOT";

export const turnSnapshotPath = (meta: string, ws: string) => join(meta, "turn", `${ws}.json`);

const git = (dir: string, args: string[], env: NodeJS.ProcessEnv = process.env) =>
  execFileSync("git", ["-C", dir, ...args], { env, encoding: "utf8", timeout: GIT_TIMEOUT_MS, stdio: ["ignore", "pipe", "ignore"], maxBuffer: 64 * 1024 * 1024 }).trim();

/** The tree object of `dir`'s worktree as it is now (HEAD plus every change, untracked files included); undefined when git fails. */
export function worktreeTree(dir: string): string | undefined {
  const tmp = mkdtempSync(join(tmpdir(), "overbridge-turn-"));
  const env = { ...process.env, GIT_INDEX_FILE: join(tmp, "index") };

  try {
    try {
      git(dir, ["read-tree", "HEAD"], env);
    } catch {
      // no commit yet: start from an empty index
    }

    git(dir, ["add", "-A", "--", "."], env);

    return git(dir, ["write-tree"], env) || undefined;
  } catch {
    return undefined;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

/** The repo worktrees directly under a workspace folder: its subfolders holding a `.git`. */
export function workspaceRepos(ws: string): string[] {
  try {
    return readdirSync(wsDir(ws))
      .filter((name) => {
        try {
          statSync(join(wsDir(ws), name, ".git"));

          return !name.startsWith(".");
        } catch {
          return false;
        }
      })
      .sort();
  } catch {
    return [];
  }
}

/** Record every repo's tree as the start of a turn; repos where git fails are left out, so a turn diff never guesses. */
export function snapshotTurn(meta: string, ws: string, now = Date.now(), budgetMs = SNAPSHOT_BUDGET_MS) {
  if (process.env[NO_SNAPSHOT_ENV]) return rmSync(turnSnapshotPath(meta, ws), { force: true });

  const trees: Record<string, string> = {};
  const deadline = Date.now() + budgetMs;

  for (const repo of workspaceRepos(ws)) {
    if (Date.now() > deadline) break;

    const tree = worktreeTree(join(wsDir(ws), repo));

    if (tree) trees[repo] = tree;
  }

  const file = turnSnapshotPath(meta, ws);

  // nothing recorded: drop the last turn's start rather than let the turn view diff from the wrong point
  if (!Object.keys(trees).length) return rmSync(file, { force: true });

  const tmp = `${file}.${process.pid}.tmp`;

  mkdirSync(join(meta, "turn"), { recursive: true });

  try {
    writeFileSync(tmp, JSON.stringify({ at: now, trees }));
    renameSync(tmp, file);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }
}

export interface TurnSnapshot {
  at: number;
  trees: Record<string, string>;
}

/** The recorded turn start, or undefined when none was taken (no prompt yet, or an unreadable file). */
export function readTurnSnapshot(meta: string, ws: string): TurnSnapshot | undefined {
  try {
    const raw = parseJson(readFileSync(turnSnapshotPath(meta, ws), "utf8"));

    if (!isJsonObject(raw)) return undefined;

    const at = numberField(raw, "at");
    const trees = objectField(raw, "trees");

    if (at === undefined || !trees) return undefined;

    const out: Record<string, string> = {};

    for (const [repo, tree] of Object.entries(trees)) if (isJsonString(tree) && /^[0-9a-f]{40,64}$/.test(tree)) out[repo] = tree;

    return { at, trees: out };
  } catch {
    return undefined;
  }
}
