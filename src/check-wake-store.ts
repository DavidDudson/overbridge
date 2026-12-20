import { createHash } from "node:crypto";
import { closeSync, existsSync, lstatSync, mkdirSync, openSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { EMPTY_WAKE, WakeOutcome, type WakeBatch, type WakeEntry, type WakeFile, type WakeResult, wakeReport } from "./check-wake";
import { metaDir, wsTmpPath } from "./paths";
import { withLock, writeJsonAtomic } from "./progress-facts";
import { isNumber, isRecord, isString, type Json } from "./util";

const wakeDir = (meta: string = metaDir()): string => join(meta, "check-wake");

const wakePath = (ws: string, meta?: string): string => join(wakeDir(meta), `${ws}.json`);

const lockPath = (ws: string, meta?: string): string => join(wakeDir(meta), `${ws}.lock`);

const OUTCOMES: readonly WakeOutcome[] = Object.values(WakeOutcome);

const outcomeOf = (raw: Json | undefined): WakeOutcome | undefined => OUTCOMES.find((o) => o === raw);

function parseResult(v: Json | undefined): WakeResult | undefined {
  if (!isRecord(v) || !isNumber(v.exit) || !isString(v.tail) || !isNumber(v.endedAtMs)) {
    return undefined;
  }

  const outcome = outcomeOf(v.outcome);

  return outcome ? { exit: v.exit, outcome, tail: v.tail, endedAtMs: v.endedAtMs } : undefined;
}

function parseEntry(v: Json): WakeEntry[] {
  if (!isRecord(v) || !isString(v.repo) || !isString(v.command) || !isString(v.stamp) || !isString(v.passDir)) {
    return [];
  }

  const entry: WakeEntry = { repo: v.repo, command: v.command, stamp: v.stamp, passDir: v.passDir };
  const result = parseResult(v.result);

  if (result) {
    entry.result = result;
  }

  if (isNumber(v.missingSinceMs)) {
    entry.missingSinceMs = v.missingSinceMs;
  }

  return [entry];
}

const parseBatch = (v: Json): WakeBatch[] =>
  isRecord(v) && isString(v.id) && isNumber(v.createdAtMs) && Array.isArray(v.entries) ? [{ id: v.id, createdAtMs: v.createdAtMs, entries: v.entries.flatMap(parseEntry) }] : [];

function parseWake(raw: Json): WakeFile {
  return isRecord(raw) && Array.isArray(raw.batches) ? { batches: raw.batches.flatMap(parseBatch) } : EMPTY_WAKE;
}

export function readWake(ws: string, meta?: string): WakeFile {
  try {
    return parseWake(JSON.parse(readFileSync(wakePath(ws, meta), "utf8")));
  } catch {
    return EMPTY_WAKE;
  }
}

export const wakeWorkspaces = (meta?: string): string[] =>
  existsSync(wakeDir(meta)) ? readdirSync(wakeDir(meta)).flatMap((name) => (name.endsWith(".json") ? [name.slice(0, -".json".length)] : [])) : [];

export function updateWake(ws: string, fn: (file: WakeFile) => WakeFile, meta?: string): boolean {
  return withLock(lockPath(ws, meta), () => {
    const next = fn(readWake(ws, meta));

    if (next.batches.length) {
      writeJsonAtomic(wakePath(ws, meta), next);
    } else {
      rmSync(wakePath(ws, meta), { force: true });
    }
  });
}

export const dropWake = (ws: string, meta?: string): void => rmSync(wakePath(ws, meta), { force: true });

export function writeWakeReport(ws: string, batches: readonly WakeBatch[]): string {
  const dir = join(wsTmpPath(ws), "check-wake");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const st = lstatSync(dir);

  if (st.isSymbolicLink() || !st.isDirectory()) {
    throw new Error(`${dir} is not a plain folder, so the check results are not written there; remove it and the next tick writes them`);
  }

  const file = join(dir, `${createHash("sha256").update(batches.map((b) => b.id).join("_")).digest("hex").slice(0, 24)}.txt`);
  rmSync(file, { force: true });
  const fd = openSync(file, "wx", 0o600);

  try {
    writeFileSync(fd, `${wakeReport(batches)}\n`);
  } finally {
    closeSync(fd);
  }

  return file;
}
