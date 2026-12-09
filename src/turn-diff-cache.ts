/**
 * Turn diffs never change: a turn's start and end are git trees, so the diff between them is fixed by those two ids. The hook
 * writes each turn's raw diff here when the turn stops (`closeTurn`), and the diff viewer reads it back instead of running git,
 * which is what makes moving down the turns panel instant. The hook imports this, so it imports node builtins only.
 */
import { createHash } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const turnDiffDir = (meta: string) => join(meta, "turn-diff");

/** Lines of context the cached diff holds: the viewer asks git for the larger of the repo's two settings, never less than this. */
export const MIN_CONTEXT = 3;

/** The `git diff` arguments every focused view is built from, shared so a precomputed diff is the one the viewer would have read. */
export const focusedDiffArgs = (context: number, base: string, target?: string): string[] => [
  "-c",
  "core.quotepath=off",
  "diff",
  "--no-ext-diff",
  "--no-textconv",
  "--no-color",
  "--src-prefix=a/",
  "--dst-prefix=b/",
  "--submodule=short",
  "--ignore-submodules=none",
  "-M",
  `-U${context}`,
  base,
  ...(target ? [target] : []),
  "--",
];

const keyOf = (base: string, target: string, context: number) => createHash("sha1").update(`${base}\0${target}\0${context}`).digest("hex");

const fileOf = (meta: string, base: string, target: string, context: number) => join(turnDiffDir(meta), `${keyOf(base, target, context)}.diff`);

/** The cached diff of two trees at `context` lines; undefined when none is kept. */
export function readCachedDiff(meta: string, base: string, target: string, context: number): string | undefined {
  try {
    return readFileSync(fileOf(meta, base, target, context), "utf8");
  } catch {
    return undefined;
  }
}

/** Keep the diff of two trees; best effort, an atomic rename so a reader never sees half a file. */
export function writeCachedDiff(meta: string, base: string, target: string, context: number, text: string) {
  const file = fileOf(meta, base, target, context);
  const tmp = `${file}.${process.pid}.tmp`;

  try {
    mkdirSync(turnDiffDir(meta), { recursive: true, mode: 0o700 });
    writeFileSync(tmp, text, { mode: 0o600 });
    renameSync(tmp, file);
  } catch {
    rmSync(tmp, { force: true });
  }
}

/** A cached diff untouched this long is dropped: its turn has left the ring. */
export const CACHE_MAX_AGE_MS = 3 * 24 * 60 * 60 * 1000;

export function pruneDiffCache(meta: string, now = Date.now(), maxAgeMs = CACHE_MAX_AGE_MS) {
  try {
    for (const name of readdirSync(turnDiffDir(meta))) {
      const file = join(turnDiffDir(meta), name);

      if (now - statSync(file).mtimeMs > maxAgeMs) rmSync(file, { force: true });
    }
  } catch {
    // no cache folder yet
  }
}
