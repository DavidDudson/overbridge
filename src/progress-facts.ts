import { mkdirSync, readFileSync, renameSync, rmdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { cachedRead } from "./gauge";
import { metaDir } from "./paths";
import type { CheckOutcome, LocalFacts } from "./progress";
import { isNumber, isRecord, type Json } from "./util";

/** `<meta>/progress/<ws>.json`: what the workspace's own checks and reviews found, for the progress bar. Writes are best effort. */

export const progressFactsPath = (ws: string, meta = metaDir()) => join(meta, "progress", `${ws}.json`);

/** The file's format. Older files keyed checks by command group, which this build cannot read, so their checks are dropped. */
const FACTS_VERSION = 2;

/** A check's key: its repo and its redacted command, so a pass clears only a failure of the same command in the same repo. */
export const checkKey = (repo: string, command: string) => `${repo}\t${command}`;

const LOCK_WAIT_MS = 2_000;
const LOCK_STALE_MS = 10_000;
const LOCK_POLL_MS = 10;

const num = (v: Json | undefined): number | undefined => (isNumber(v) ? v : undefined);

function parseOutcome(raw: Json): CheckOutcome | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }

  const outcome: CheckOutcome = {};
  const okAt = num(raw.okAt);
  const failAt = num(raw.failAt);

  if (okAt !== undefined) {
    outcome.okAt = okAt;
  }

  if (failAt !== undefined) {
    outcome.failAt = failAt;
  }

  return outcome;
}

/** The file's facts; anything misshapen is dropped field by field. */
export function parseLocalFacts(raw: Json): LocalFacts | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }

  const checks = isRecord(raw.checks) && raw.v === FACTS_VERSION ? Object.fromEntries(Object.entries(raw.checks).flatMap(([g, v]): [string, CheckOutcome][] => {
    const o = parseOutcome(v);

    return o ? [[g, o]] : [];
  })) : undefined;

  const facts: LocalFacts = {};
  const markedAt = num(raw.markedAt);

  if (checks) {
    facts.checks = checks;
  }

  if (isRecord(raw.review) && isNumber(raw.review.at) && isNumber(raw.review.findings)) {
    facts.review = { at: raw.review.at, findings: raw.review.findings };

    if (isNumber(raw.review.fixed)) facts.review.fixed = raw.review.fixed;
  }

  if (markedAt !== undefined) {
    facts.markedAt = markedAt;
  }

  return facts;
}

/** `ws`'s facts, re-read only when the file changes; none when it is missing or unreadable. */
export const readLocalFacts = (ws: string, meta = metaDir()): LocalFacts => cachedRead(progressFactsPath(ws, meta), parseLocalFacts) ?? {};

function readFresh(file: string): LocalFacts {
  try {
    return parseLocalFacts(JSON.parse(readFileSync(file, "utf8"))) ?? {};
  } catch {
    return {};
  }
}

/** One try at the lock; a lock older than `LOCK_STALE_MS` is removed so the next try can take it. */
function tryLock(dir: string): boolean {
  try {
    mkdirSync(dir);

    return true;
  } catch {
    try {
      // a writer that died holding the lock must not block every later one
      if (Date.now() - statSync(dir).mtimeMs > LOCK_STALE_MS) {
        rmdirSync(dir);
      }
    } catch {
      // the lock went away between the two calls
    }

    return false;
  }
}

/** The lock, tried once and then every `LOCK_POLL_MS` until `waitMs` has passed. */
function acquire(dir: string, waitMs: number): boolean {
  const deadline = Date.now() + waitMs;

  if (tryLock(dir)) {
    return true;
  }

  while (Date.now() < deadline) {
    Bun.sleepSync(LOCK_POLL_MS);

    if (tryLock(dir)) {
      return true;
    }
  }

  return false;
}

/** Run `fn` holding the mkdir lock `dir`; false, without running it, when the lock cannot be taken within `waitMs`. */
export function withLock(dir: string, fn: () => void, waitMs = LOCK_WAIT_MS): boolean {
  mkdirSync(dirname(dir), { recursive: true });

  if (!acquire(dir, waitMs)) {
    return false;
  }

  try {
    fn();
  } finally {
    rmdirSync(dir);
  }

  return true;
}

/** Write `value` as JSON by rename, so a reader never sees half a file. */
export function writeJsonAtomic<T>(file: string, value: T): void {
  mkdirSync(dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  // check keys hold command lines, and redaction is best effort, so only the owner reads the file
  writeFileSync(tmp, `${JSON.stringify(value)}\n`, { mode: 0o600 });
  renameSync(tmp, file);
}

/** Apply `change` to `ws`'s facts under the lock. Never throws: the bar is a view, and a check's result must not depend on it. */
export function updateLocalFacts(ws: string, change: (f: LocalFacts) => LocalFacts, meta = metaDir()): void {
  const file = progressFactsPath(ws, meta);
  const lockDir = `${file}.lock`;

  try {
    mkdirSync(dirname(file), { recursive: true });

    void withLock(lockDir, () => writeJsonAtomic(file, { ...change(readFresh(file)), v: FACTS_VERSION }));
  } catch {
    // best effort
  }
}

export const CheckResult = { Passed: "passed", Failed: "failed" } as const;

export type CheckResult = (typeof CheckResult)[keyof typeof CheckResult];

/** `checks` with check `key`'s latest run. */
export const withCheck = (f: LocalFacts, key: string, result: CheckResult, at: number): LocalFacts => ({
  ...f,
  checks: { ...f.checks, [key]: { ...f.checks?.[key], ...(result === CheckResult.Passed ? { okAt: at } : { failAt: at }) } },
});

/** A mob-review panel ran and kept `findings` to fix. */
export const withReview = (f: LocalFacts, findings: number, at: number): LocalFacts => ({ ...f, review: { at, findings } });

/** Adds `fixed` to how many of the last panel's findings were fixed (`review outcome`, once per call). */
export const withFixed = (f: LocalFacts, fixed: number): LocalFacts => (f.review ? { ...f, review: { ...f.review, fixed: (f.review.fixed ?? 0) + fixed } } : f);

/** The panel's fixes are in (`review mark`). */
export const withMarked = (f: LocalFacts, at: number): LocalFacts => ({ ...f, markedAt: at });

export const recordCheckOutcome = (ws: string, group: string, result: CheckResult, at = Date.now(), meta = metaDir()) =>
  updateLocalFacts(ws, (f) => withCheck(f, group, result, at), meta);

export const recordReviewFindings = (ws: string, findings: number, at = Date.now(), meta = metaDir()) => updateLocalFacts(ws, (f) => withReview(f, findings, at), meta);

export const recordReviewFixed = (ws: string, fixed: number, meta = metaDir()) => updateLocalFacts(ws, (f) => withFixed(f, fixed), meta);

export const recordReviewMarked = (ws: string, at = Date.now(), meta = metaDir()) => updateLocalFacts(ws, (f) => withMarked(f, at), meta);

/** Forget `ws`'s facts under the writers' lock, so new work on the workspace does not inherit the last item's checks and reviews. */
export const clearLocalFacts = (ws: string, meta = metaDir()) => updateLocalFacts(ws, () => ({}), meta);
