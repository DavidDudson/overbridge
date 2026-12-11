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
import { isJsonObject, isJsonString, numberField, objectField, parseJson, stringField, type JsonValue } from "./json";
import { focusedDiffArgs, MIN_CONTEXT, pruneDiffCache, writeCachedDiff } from "./turn-diff-cache";
import { wsDir } from "./paths";

const GIT_TIMEOUT_MS = 10_000;

/** The hook holds the prompt while it runs, so repos together get about this long: no repo starts once it is spent (a repo already running may overrun it). */
export const SNAPSHOT_BUDGET_MS = 15_000;

/** Set to anything to stop the hook taking turn snapshots (the turn view then says no turn was recorded). */
export const NO_SNAPSHOT_ENV = "OVERBRIDGE_NO_TURN_SNAPSHOT";

export const turnSnapshotPath = (meta: string, ws: string) => join(meta, "turn", `${ws}.json`);

const gitRaw = (dir: string, args: string[], env: NodeJS.ProcessEnv = process.env) =>
  execFileSync("git", ["-C", dir, ...args], { env, encoding: "utf8", timeout: GIT_TIMEOUT_MS, stdio: ["ignore", "pipe", "ignore"], maxBuffer: 64 * 1024 * 1024 });

const git = (dir: string, args: string[], env: NodeJS.ProcessEnv = process.env) => gitRaw(dir, args, env).trim();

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

/** Each repo's worktree tree as it is now, for the repos named (or every repo of the workspace); repos where git fails are left out. */
function treesNow(ws: string, repos: readonly string[], budgetMs: number) {
  const found: [string, string][] = [];
  const deadline = Date.now() + budgetMs;

  for (const repo of repos) {
    if (Date.now() > deadline) break;

    const tree = worktreeTree(join(wsDir(ws), repo));

    if (tree) found.push([repo, tree]);
  }

  return Object.fromEntries(found);
}

/** Record every repo's tree as the start of a turn; repos where git fails are left out, so a turn diff never guesses. */
export function snapshotTurn(meta: string, ws: string, now = Date.now(), budgetMs = SNAPSHOT_BUDGET_MS, prompt?: string) {
  if (process.env[NO_SNAPSHOT_ENV]) return rmSync(turnSnapshotPath(meta, ws), { force: true });

  const trees = treesNow(ws, workspaceRepos(ws), budgetMs);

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

  // a turn that was interrupted fired no Stop: it ended where this one begins
  writeTurnRing(meta, ws, startTurn(endTurn(readTurnRing(meta, ws), trees), now, trees, promptTitle(prompt)));
}

/** How much of a prompt the turns panel keeps: its first line, squeezed and cut. */
export const PROMPT_TITLE_CHARS = 200;

const NOTIFICATION_TAG = /<task-notification[\s>]/g;

const tagText = (block: string, tag: string) => new RegExp(`<${tag}>([\\s\\S]*?)</${tag}>`).exec(block)?.[1]?.replace(/\s+/g, " ").trim();

/**
 * A prompt that is a `<task-notification>` (a background task, agent or check finished) is named by what it says: `task: <summary>`,
 * else its status and id, and `(+N more)` when several arrived together. Undefined for any other prompt.
 */
function notificationTitle(prompt: string): string | undefined {
  const count = prompt.match(NOTIFICATION_TAG)?.length ?? 0;

  if (!count || !prompt.trimStart().startsWith("<task-notification")) return undefined;

  const summary = tagText(prompt, "summary");
  const id = tagText(prompt, "task-id");
  const status = tagText(prompt, "status");
  const named = summary ?? ([status, id && `#${id}`].filter(Boolean).join(" ") || "finished");

  return `task: ${named}${count > 1 ? ` (+${count - 1} more)` : ""}`.slice(0, PROMPT_TITLE_CHARS);
}

export function promptTitle(prompt: string | undefined): string | undefined {
  if (prompt) {
    const named = notificationTitle(prompt);

    if (named) return named;
  }

  const line = prompt?.split("\n").map((l) => l.replace(/\s+/g, " ").trim()).find(Boolean);

  return line ? line.slice(0, PROMPT_TITLE_CHARS) : undefined;
}

/** One turn's trees: where each repo stood when the prompt began, and when the turn stopped (unset while it runs). */
export interface RingTurn {
  at: number;
  start: Record<string, string>;
  end?: Record<string, string>;
  /** The first line of the prompt that began the turn (`promptTitle`), kept in this file only, never in the history. */
  prompt?: string;
  /** When the turn stopped; set with `end`. */
  endedAt?: number;
  /** What the turn changed, start tree to end tree: one entry per file, biggest change first, cut at `MAX_TURN_FILES`. */
  files?: TurnFile[];
}

export interface TurnFile {
  repo: string;
  path: string;
  added: number;
  deleted: number;
}

/** Files a turn's record names; a bigger turn keeps its largest changes. */
export const MAX_TURN_FILES = 100;

/** How many turns the ring keeps; an older turn's panel then says it is gone. */
export const TURN_RING_MAX = 20;

export const turnRingPath = (meta: string, ws: string) => join(meta, "turn", `${ws}.ring.json`);

const TREE_RE = /^[0-9a-f]{40,64}$/;

function treeMap(raw: JsonValue | undefined) {
  if (!isJsonObject(raw)) return undefined;

  const out: Record<string, string> = {};

  for (const [repo, tree] of Object.entries(raw)) if (isJsonString(tree) && TREE_RE.test(tree)) out[repo] = tree;

  return out;
}

/** The recorded turns, oldest first; empty when none, or when the file cannot be read. */
export function readTurnRing(meta: string, ws: string): RingTurn[] {
  try {
    const raw = parseJson(readFileSync(turnRingPath(meta, ws), "utf8"));

    if (!Array.isArray(raw)) return [];

    return raw.flatMap((item): RingTurn[] => {
      if (!isJsonObject(item)) return [];

      const at = numberField(item, "at");
      const start = treeMap(item.start);

      if (at === undefined || !start) return [];

      const end = treeMap(item.end);
      const turn: RingTurn = { at, start };

      if (end) turn.end = end;
      const prompt = stringField(item, "prompt");
      const endedAt = numberField(item, "endedAt");

      if (prompt) turn.prompt = prompt;

      if (endedAt !== undefined) turn.endedAt = endedAt;

      if (Array.isArray(item.files)) {
        const files = item.files.flatMap((f): TurnFile[] => {
          if (!isJsonObject(f)) return [];
          const [repo, path, added, deleted] = [stringField(f, "repo"), stringField(f, "path"), numberField(f, "added"), numberField(f, "deleted")];

          return repo !== undefined && path !== undefined && added !== undefined && deleted !== undefined ? [{ repo, path, added, deleted }] : [];
        });

        turn.files = files;
      }

      return [turn];
    });
  } catch {
    return [];
  }
}

/** The ring after a turn began at `at`; a turn that started at the same time replaces the one before (a repeat of the same prompt), and the oldest fall off. */
export const startTurn = (ring: readonly RingTurn[], at: number, start: Record<string, string>, prompt?: string): RingTurn[] =>
  [...ring.filter((t) => t.at !== at), prompt ? { at, start, prompt } : { at, start }].slice(-TURN_RING_MAX);

/** The ring with the newest turn closed at `end`; a turn already closed stays as it is. */
export const endTurn = (ring: readonly RingTurn[], end: Record<string, string>, extra: { endedAt?: number; files?: TurnFile[] } = {}): RingTurn[] =>
  ring.map((t, i) => (i === ring.length - 1 && !t.end ? { ...t, end, ...extra } : t));

/** The mod stamps a turn's start on its own clock, a little either side of the hook's. */
export const TURN_CLOCK_SKEW_MS = 2_000;

/** The turn running when `ms` happened: the newest that began at or before it (within the clock skew); undefined when none did. */
export const turnAt = (ring: readonly RingTurn[], ms: number): RingTurn | undefined => ring.findLast((t) => t.at <= ms + TURN_CLOCK_SKEW_MS);

function writeTurnRing(meta: string, ws: string, ring: readonly RingTurn[]) {
  const file = turnRingPath(meta, ws);
  const tmp = `${file}.${process.pid}.tmp`;

  mkdirSync(join(meta, "turn"), { recursive: true });

  try {
    writeFileSync(tmp, JSON.stringify(ring), { mode: 0o600 });
    renameSync(tmp, file);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }
}

/** The turn stopped: record each repo's tree now as the newest turn's end, so its panel diffs exactly start to end. */
export function closeTurn(meta: string, ws: string, budgetMs = SNAPSHOT_BUDGET_MS) {
  if (process.env[NO_SNAPSHOT_ENV]) return;

  const ring = readTurnRing(meta, ws);
  const last = ring.at(-1);

  if (!last || last.end) return;

  const began = Date.now();
  const end = treesNow(ws, Object.keys(last.start), budgetMs);

  if (!Object.keys(end).length) return;

  // the extra git reads stop once the snapshot budget is spent: the panel and viewer then run git themselves
  const spent = () => Date.now() - began > budgetMs;
  const files = spent() ? [] : turnFiles(ws, last.start, end);

  writeTurnRing(meta, ws, endTurn(ring, end, { endedAt: Date.now(), files }));

  if (spent()) return;

  precomputeDiffs(meta, ws, last.start, end);
  pruneDiffCache(meta);
}

/** Each changed file between the two trees of every repo, largest change first; a repo where git fails adds none. */
export function turnFiles(ws: string, start: Record<string, string>, end: Record<string, string>): TurnFile[] {
  const out: TurnFile[] = [];

  for (const [repo, base] of Object.entries(start)) {
    const target = end[repo];

    if (!target || target === base) continue;

    try {
      for (const line of git(join(wsDir(ws), repo), ["-c", "core.quotepath=off", "diff", "--numstat", "--no-renames", "--no-ext-diff", base, target, "--"]).split("\n")) {
        const m = /^(\d+|-)\t(\d+|-)\t(.+)$/.exec(line);

        if (m) out.push({ repo, path: m[3]!, added: m[1] === "-" ? 0 : Number(m[1]), deleted: m[2] === "-" ? 0 : Number(m[2]) });
      }
    } catch {
      // no files for this repo: the panel then shows the turn without a size
    }
  }

  return out.sort((a, b) => b.added + b.deleted - (a.added + a.deleted)).slice(0, MAX_TURN_FILES);
}

/** The turn's raw diff, kept for the viewer (`turn-diff-cache.ts`): the turn panel then moves between turns without running git. */
function precomputeDiffs(meta: string, ws: string, start: Record<string, string>, end: Record<string, string>) {
  for (const [repo, base] of Object.entries(start)) {
    const target = end[repo];

    if (!target || target === base) continue;

    try {
      writeCachedDiff(meta, base, target, MIN_CONTEXT, gitRaw(join(wsDir(ws), repo), focusedDiffArgs(MIN_CONTEXT, base, target)));
    } catch {
      // the viewer runs git itself
    }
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
