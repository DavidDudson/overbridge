import { mkdirSync, readdirSync, rmdirSync, rmSync, statSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { bounded } from "./bounded";
import { type DecoratorStdin, type ListDecor, listDecor } from "./decor-lists";
import {
  cleanText,
  decorError,
  type DecorInput,
  type DecorRecord,
  inputKey,
  MAX_ERROR_COLS,
  parseRecord,
  parseRefresh,
  parseStarted,
  runDue,
  specsFor,
  type Started,
} from "./decorators";
import { isJsonNumber, isJsonObject, isJsonString, type JsonValue } from "./json";
import { cachedRead } from "./gauge";
import { metaDir, selfCommand } from "./paths";
import { pidAlive } from "./proc";
import { writeJsonAtomic } from "./progress-facts";
import { type DecoratorList, type DecoratorSpec } from "./project-config";
import { cachedRootLayers, resetRootLayersCache } from "./config-read";
import { isOlder } from "./stamp";
import { errorMessage, spawnCwd } from "./util";

/**
 * The I/O of decorators (`src/decorators.ts`). A sidebar that has gathered its cards asks `decorateTick` which decorators
 * are due; for each it claims the decorator's lock (one run at a time across every sidebar and a run started by hand),
 * which also stamps the start, writes the input it gathered and starts `overbridge decorators run <id> --token <t>`
 * detached and bounded, so the pane never waits. The child runs the command in a process group of its own, bounded by
 * `timeout-seconds`, and writes `<meta>/decorators/<id>.json`, which every sidebar reads. With no decorators configured,
 * nothing here runs.
 */

/** A lock this much older than its decorator's time limit was left by a run that died: it is taken over. */
const STALE_LOCK_MARGIN_MS = 30_000;

/** The detached run's own limit: the decorator's, plus time to start and to write its record. */
const RUN_MARGIN_MS = 15_000;

export const decoratorsDir = (meta = metaDir()) => join(meta, "decorators");

/**
 * The name of a decorator's run for one list, which its record, input, start stamp and lock files take: the id for the
 * sidebar's workspaces (the files a decorator had before it could name lists), `<id>@<list>` for the others. An id cannot
 * hold `@`, so no run's name is another's.
 */
export const runName = (id: string, list: DecoratorList): string => (list === "workspaces" ? id : `${id}@${list}`);
const recordFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.json`);
export const inputFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.input.json`);
const startedFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.started.json`);
export const refreshFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.refresh.json`);
export const lockDir = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.lock`);
const OWNER_FILE = "owner.json";
const ownerFile = (id: string, meta = metaDir()) => join(lockDir(id, meta), OWNER_FILE);

/** The root config's decorators (`cachedRootLayers`, read at most every 30 s); none when the config is missing or broken. */
export function configuredDecorators(now: () => number = Date.now): readonly DecoratorSpec[] {
  // a broken root config is reported by every other reader of it; the cards just go undecorated
  return cachedRootLayers(now())?.decorators ?? [];
}

/** Forget the cached decorators list (tests). */
export function resetDecoratorsCache(): void {
  resetRootLayersCache();
}

/** A decorator's record, read through the mtime cache, so an unchanged file is not parsed again on every poll. */
export const readRecord = (id: string, meta = metaDir()): DecorRecord | undefined => cachedRead(recordFile(id, meta), parseRecord);

export const writeRecord = (id: string, record: DecorRecord, meta = metaDir()): void => writeJsonAtomic(recordFile(id, meta), record);

/** When the decorator's last run was claimed, and on which input. */
export const readStarted = (id: string, meta = metaDir()): Started | undefined => cachedRead(startedFile(id, meta), parseStarted);

/** When `overbridge decorators refresh` last asked for a run. */
export const readRefresh = (id: string, meta = metaDir()): number | undefined => cachedRead(refreshFile(id, meta), parseRefresh);

/** Who holds a run lock: the claim's token and time, and the run's pid once it has started. */
interface LockOwner {
  token: string;
  at: number;
  pid?: number;
}

function parseOwner(raw: JsonValue): LockOwner | undefined {
  if (!isJsonObject(raw) || !isJsonString(raw.token) || !isJsonNumber(raw.at)) return undefined;

  return isJsonNumber(raw.pid) ? { token: raw.token, at: raw.at, pid: raw.pid } : { token: raw.token, at: raw.at };
}

const readOwner = (id: string, meta: string): LockOwner | undefined => cachedRead(ownerFile(id, meta), parseOwner);

/** `mkdir` of the lock directory, which is atomic: of several claimants at once, one wins. */
function takeLock(dir: string): boolean {
  try {
    mkdirSync(dir);

    return true;
  } catch {
    return false;
  }
}

/**
 * Remove a lock directory: only its owner file (and a temporary copy a crashed write left), then the directory itself, never
 * recursively. A lock already gone is no error.
 */
function dropLock(id: string, meta: string): void {
  const dir = lockDir(id, meta);
  let names: string[];

  try {
    names = readdirSync(dir);
  } catch {
    return;
  }

  for (const name of names) if (name.startsWith(OWNER_FILE)) rmSync(join(dir, name), { force: true });

  try {
    rmdirSync(dir);
  } catch {
    // gone, or holding something no claim writes: it goes stale and is left for a person to look at
  }
}

/**
 * Whether a held lock was left by a run that died: its run's pid is gone, or the lock (its claim, else the directory) is
 * older than the run could last. A lock stamped ahead of now by more than that (the clock stepped back) is old too.
 */
export function isStaleLock(owner: LockOwner | undefined, dirMtime: number, now: number, spec: DecoratorSpec, alive: (pid: number) => boolean = pidAlive): boolean {
  if (owner?.pid !== undefined && !alive(owner.pid)) return true;

  return isOlder(owner?.at ?? dirMtime, now, spec.timeoutSeconds * 1000 + RUN_MARGIN_MS + STALE_LOCK_MARGIN_MS);
}

/** Where and as whom `claimRun` claims: the meta directory, how a pid is checked for life, and the run's name (`runName`). */
interface ClaimOptions {
  meta?: string;
  alive?: (pid: number) => boolean;
  name?: string;
}

/** Where `startRun` writes the input, and the list the run decorates. */
interface StartOptions {
  meta?: string;
  list?: DecoratorList;
}

/**
 * Claim `spec`'s run: take its lock (or a stale one over), record the claim's token as the lock's owner and stamp the start
 * on `key`. Returns the token, which the run releases the lock with; undefined when another run holds it.
 */
export function claimRun(spec: DecoratorSpec, now: number, key: string, opts: ClaimOptions = {}): string | undefined {
  const { meta = metaDir(), alive = pidAlive, name = spec.id } = opts;
  const dir = lockDir(name, meta);
  mkdirSync(dirname(dir), { recursive: true });

  if (!takeLock(dir)) {
    let mtime: number;

    try {
      mtime = statSync(dir).mtimeMs;
    } catch {
      return undefined;
    }

    if (!isStaleLock(readOwner(name, meta), mtime, now, spec, alive)) return undefined;
    dropLock(name, meta);

    // another claimant may take it between the two: it then holds it
    if (!takeLock(dir)) return undefined;
  }

  const token = randomUUID();
  writeJsonAtomic(ownerFile(name, meta), { token, at: now });
  writeJsonAtomic(startedFile(name, meta), { key, at: now });

  return token;
}

/** Release `id`'s lock if `token` still owns it; a lock another claim took over is left to its owner. */
export function releaseRun(id: string, token: string, meta = metaDir()): void {
  const owner = readOwner(id, meta);

  if (owner !== undefined && owner.token !== token) return;
  dropLock(id, meta);
}

/** Record the run's pid with the lock, so a claimant can see the run is gone without waiting out the lock's age. */
function recordPid(id: string, token: string, pid: number, meta: string): void {
  const owner = readOwner(id, meta);

  if (owner?.token === token) writeJsonAtomic(ownerFile(id, meta), { ...owner, pid });
}

/** The `overbridge decorators run` arguments of `id`'s run for `list`: `--list` only when it is not the workspaces. */
export const runArgs = (id: string, list: DecoratorList, token: string): string[] => ["decorators", "run", id, ...(list === "workspaces" ? [] : ["--list", list]), "--token", token];

/** Hand `input` to a detached, bounded `overbridge decorators run <id>` for `list`; the lock is released when it cannot start. */
export function startRun(spec: DecoratorSpec, key: string, input: DecoratorStdin, token: string, opts: StartOptions = {}): void {
  const { meta = metaDir(), list = "workspaces" } = opts;
  const name = runName(spec.id, list);

  try {
    writeJsonAtomic(inputFile(name, meta), { key, input });
    const proc = Bun.spawn({ cmd: [...selfCommand(), ...runArgs(spec.id, list, token)], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });
    void bounded(proc, spec.timeoutSeconds * 1000 + RUN_MARGIN_MS);
    proc.unref();
    recordPid(name, token, proc.pid, meta);
  } catch (e) {
    releaseRun(name, token, meta);
    throw e;
  }
}

/** Record a decorator that could not start: its last rows stay, with why; the start is stamped, so it is not retried every poll. */
function recordStartFailure(id: string, key: string, record: DecorRecord, now: number, meta = metaDir()): void {
  try {
    writeJsonAtomic(startedFile(id, meta), { key, at: now });
    writeRecord(id, record, meta);
  } catch {
    // the disk refuses even this: the footer shows the error from this poll's own copy
  }
}

/**
 * What a decorate turn reads and starts. Injectable, so tests start nothing. `name` is the run's name (`runName`): the
 * record, start stamp and lock are per list; a refresh (`refreshAt`) is per decorator, so it reaches every list it names.
 */
export interface DecorateDeps {
  read: (name: string) => DecorRecord | undefined;
  started: (name: string) => Started | undefined;
  refreshAt: (id: string) => number | undefined;
  claim: (spec: DecoratorSpec, now: number, key: string, name: string) => string | undefined;
  start: (spec: DecoratorSpec, key: string, input: DecoratorStdin, token: string, list: DecoratorList) => void;
  failed: (name: string, key: string, record: DecorRecord, now: number) => void;
  now: () => number;
}

const realDecorateDeps: DecorateDeps = {
  read: (name) => readRecord(name),
  started: (name) => readStarted(name),
  refreshAt: (id) => readRefresh(id),
  claim: (spec, now, key, name) => claimRun(spec, now, key, { name }),
  start: (spec, key, input, token, list) => startRun(spec, key, input, token, { list }),
  failed: (name, key, record, now) => recordStartFailure(name, key, record, now),
  now: Date.now,
};

/** The last start a record stands for, for a decorator whose start file is missing. */
const startedOf = (record: DecorRecord | undefined): Started | undefined => (record ? { key: record.key, at: record.at } : undefined);

/** What a list pane draws from its decorators: each row's badges and fields, and the first failed decorator's line. */
export interface ListDecorated {
  decor: ListDecor;
  error?: string;
}

/** What a list's decorations show, as one string: a turn that leaves it alone needs no redraw. */
export const decorSignature = (d: ListDecorated | undefined): string => (d ? JSON.stringify([[...d.decor.rows], d.decor.columns, d.error ?? ""]) : "");

/**
 * A list pane's decorate turn for `list`. `specs` is read on every turn (it is cached), so a config change applies; with no
 * decorator naming `list` it returns undefined at once, so the rows are not even gathered (`rows` is a thunk), nothing is
 * read and nothing runs. `decorate` starts the due decorators.
 */
export function listDecorateReader(list: DecoratorList, specs: () => readonly DecoratorSpec[] = () => configuredDecorators(), decorate: typeof decorateList = decorateList): (rows: () => { input: DecoratorStdin; key: string }) => ListDecorated | undefined {
  return (rows) => {
    const named = specsFor(list, specs());

    if (!named.length) return undefined;
    const { input, key } = rows();
    const records = decorate(list, named, input, key);
    const error = decorError(named, records);

    return error ? { decor: listDecor(named, records), error } : { decor: listDecor(named, records) };
  };
}

/** One sidebar poll's decorators over its cards (`decorateList` for the workspaces). */
export const decorateTick = (specs: readonly DecoratorSpec[], input: DecorInput, deps: DecorateDeps = realDecorateDeps): Map<string, DecorRecord | undefined> => decorateList("workspaces", specs, input, inputKey(input), deps);

/**
 * One turn of `list`'s decorators (those of `specs` that name it): start each one that is due (and whose lock this pane
 * won) on `input`, whose key is `key`, and return every record as it is now, by decorator id. A run started now shows on a
 * later turn, once its record is written. A decorator that cannot start keeps its rows and gets `could not start: <why>`,
 * and the others still run.
 */
export function decorateList(list: DecoratorList, specs: readonly DecoratorSpec[], input: DecoratorStdin, key: string, deps: DecorateDeps = realDecorateDeps): Map<string, DecorRecord | undefined> {
  const records = new Map<string, DecorRecord | undefined>();
  const now = deps.now();

  for (const spec of specsFor(list, specs)) {
    const name = runName(spec.id, list);
    const record = deps.read(name);
    records.set(spec.id, record);

    if (!runDue(deps.started(name) ?? startedOf(record), key, now, spec.refreshSeconds * 1000, deps.refreshAt(spec.id))) continue;

    try {
      const token = deps.claim(spec, now, key, name);

      if (token !== undefined) deps.start(spec, key, input, token, list);
    } catch (e) {
      const failed: DecorRecord = { key: record?.key ?? key, at: record?.at ?? now, rows: record?.rows ?? {}, error: cleanText(`could not start: ${errorMessage(e)}`, MAX_ERROR_COLS) };
      records.set(spec.id, failed);
      deps.failed(name, key, failed, now);
    }
  }

  return records;
}
