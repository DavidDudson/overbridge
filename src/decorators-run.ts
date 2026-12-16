import { mkdirSync, readdirSync, rmdirSync, rmSync, statSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import {
  cleanText,
  type DecorInput,
  type DecorRecord,
  type InputFile,
  inputKey,
  MAX_ERROR_COLS,
  MAX_OUTPUT_BYTES,
  parseDecoratorOutput,
  parseInputFile,
  parseRecord,
  parseRefresh,
  parseStarted,
  runDue,
  type Started,
} from "./decorators";
import { isJsonNumber, isJsonObject, isJsonString, type JsonValue } from "./json";
import { cachedRead } from "./gauge";
import { metaDir, root, selfCommand } from "./paths";
import { pidAlive } from "./proc";
import { writeJsonAtomic } from "./progress-facts";
import { cachedRootLayers, DECORATOR_ID_RE, type DecoratorSpec, loadRootLayers, resetRootLayersCache, rootConfigPath } from "./project-config";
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

/** After the command exits, how long its output is still read: a process it left in the background may hold the pipes open. */
const DRAIN_MS = 200;

/** Most of a decorator's stderr that is read: its first line goes in the record. */
const MAX_STDERR_BYTES = 16 * 1024;

export const decoratorsDir = (meta = metaDir()) => join(meta, "decorators");
export const recordFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.json`);
export const inputFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.input.json`);
export const startedFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.started.json`);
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

/**
 * Claim `spec`'s run: take its lock (or a stale one over), record the claim's token as the lock's owner and stamp the start
 * on `key`. Returns the token, which the run releases the lock with; undefined when another run holds it.
 */
export function claimRun(spec: DecoratorSpec, now: number, key: string, meta = metaDir(), alive: (pid: number) => boolean = pidAlive): string | undefined {
  const dir = lockDir(spec.id, meta);
  mkdirSync(dirname(dir), { recursive: true });

  if (!takeLock(dir)) {
    let mtime: number;

    try {
      mtime = statSync(dir).mtimeMs;
    } catch {
      return undefined;
    }

    if (!isStaleLock(readOwner(spec.id, meta), mtime, now, spec, alive)) return undefined;
    dropLock(spec.id, meta);

    // another claimant may take it between the two: it then holds it
    if (!takeLock(dir)) return undefined;
  }

  const token = randomUUID();
  writeJsonAtomic(ownerFile(spec.id, meta), { token, at: now });
  writeJsonAtomic(startedFile(spec.id, meta), { key, at: now });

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

/** Hand `input` to a detached, bounded `overbridge decorators run <id>`; the lock is released when it cannot start. */
export function startRun(spec: DecoratorSpec, key: string, input: DecorInput, token: string, meta = metaDir()): void {
  try {
    writeJsonAtomic(inputFile(spec.id, meta), { key, input });
    const proc = Bun.spawn({ cmd: [...selfCommand(), "decorators", "run", spec.id, "--token", token], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });
    void bounded(proc, spec.timeoutSeconds * 1000 + RUN_MARGIN_MS);
    proc.unref();
    recordPid(spec.id, token, proc.pid, meta);
  } catch (e) {
    releaseRun(spec.id, token, meta);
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

/** What a sidebar's decorate turn reads and starts. Injectable, so tests start nothing. */
export interface DecorateDeps {
  read: (id: string) => DecorRecord | undefined;
  started: (id: string) => Started | undefined;
  refreshAt: (id: string) => number | undefined;
  claim: (spec: DecoratorSpec, now: number, key: string) => string | undefined;
  start: (spec: DecoratorSpec, key: string, input: DecorInput, token: string) => void;
  failed: (id: string, key: string, record: DecorRecord, now: number) => void;
  now: () => number;
}

export const realDecorateDeps: DecorateDeps = {
  read: (id) => readRecord(id),
  started: (id) => readStarted(id),
  refreshAt: (id) => readRefresh(id),
  claim: (spec, now, key) => claimRun(spec, now, key),
  start: (spec, key, input, token) => startRun(spec, key, input, token),
  failed: (id, key, record, now) => recordStartFailure(id, key, record, now),
  now: Date.now,
};

/** The last start a record stands for, for a decorator whose start file is missing. */
const startedOf = (record: DecorRecord | undefined): Started | undefined => (record ? { key: record.key, at: record.at } : undefined);

/**
 * One sidebar poll's decorators: start each one that is due (and whose lock this sidebar won) on `input`, and return every
 * record as it is now. A run started now shows on a later poll, once its record is written. A decorator that cannot start
 * keeps its rows and gets `could not start: <why>`, and the others still run.
 */
export function decorateTick(specs: readonly DecoratorSpec[], input: DecorInput, deps: DecorateDeps = realDecorateDeps): Map<string, DecorRecord | undefined> {
  const records = new Map<string, DecorRecord | undefined>();
  const now = deps.now();
  const key = inputKey(input);

  for (const spec of specs) {
    const record = deps.read(spec.id);
    records.set(spec.id, record);

    if (!runDue(deps.started(spec.id) ?? startedOf(record), key, now, spec.refreshSeconds * 1000, deps.refreshAt(spec.id))) continue;

    try {
      const token = deps.claim(spec, now, key);

      if (token !== undefined) deps.start(spec, key, input, token);
    } catch (e) {
      const failed: DecorRecord = { key: record?.key ?? key, at: record?.at ?? now, rows: record?.rows ?? {}, error: cleanText(`could not start: ${errorMessage(e)}`, MAX_ERROR_COLS) };
      records.set(spec.id, failed);
      deps.failed(spec.id, key, failed, now);
    }
  }

  return records;
}

/** A finished decorator command. */
export interface Ran {
  code: number;
  stdout: string;
  stderr: string;
}

/** What `overbridge decorators run` reads and writes. Injectable, so tests run no command. */
export interface RunDeps {
  specs: () => readonly DecoratorSpec[];
  readInput: (id: string) => InputFile | undefined;
  read: (id: string) => DecorRecord | undefined;
  write: (id: string, record: DecorRecord) => void;
  exec: (spec: DecoratorSpec, stdin: string) => Promise<Ran>;
  claim: (spec: DecoratorSpec, now: number, key: string) => string | undefined;
  release: (id: string, token: string) => void;
  now: () => number;
}

const firstLine = (text: string): string => text.trim().split("\n")[0]!.trim();

/** Why a run failed, in one line, or undefined when it worked. */
function failureOf(spec: DecoratorSpec, ran: Ran): string | undefined {
  if (ran.code === TIMED_OUT_CODE) return `timed out after ${spec.timeoutSeconds}s`;

  if (ran.code !== 0) return `exited ${ran.code}${firstLine(ran.stderr) ? `: ${firstLine(ran.stderr)}` : ""}`;

  return undefined;
}

/**
 * `overbridge decorators run <id> [--token <t>]`: run the decorator on the input its sidebar wrote and record the rows. A
 * failed run records why and keeps the last good rows. `token` is the claim of the sidebar that started it; a run started by
 * hand claims the lock itself, and refuses while another run holds it. The lock is released whatever happens. Returns the
 * exit code.
 */
export async function runDecorator(id: string, token: string | undefined, deps: RunDeps = realRunDeps()): Promise<number> {
  let held = token;

  try {
    const spec = deps.specs().find((s) => s.id === id);

    if (!spec) {
      console.error(`overbridge decorators: no decorator '${id}' in ${rootConfigPath()}`);

      return 1;
    }

    const given = deps.readInput(id);

    if (!given) {
      console.error(`overbridge decorators: no input for '${id}' yet; a sidebar writes it when the decorator is due`);

      return 1;
    }

    const started = deps.now();
    held ??= deps.claim(spec, started, given.key);

    if (held === undefined) {
      console.error(`overbridge decorators: '${id}' is running already`);

      return 1;
    }

    const last = deps.read(id);
    let error: string | undefined;
    let rows = last?.rows ?? {};

    try {
      const ran = await deps.exec(spec, JSON.stringify(given.input));
      error = failureOf(spec, ran);

      if (!error) {
        const parsed = parseDecoratorOutput(ran.stdout);

        if ("error" in parsed) error = parsed.error;
        else rows = parsed.rows;
      }
    } catch (e) {
      error = `could not run: ${errorMessage(e)}`;
    }

    deps.write(id, error ? { key: given.key, at: started, rows, error: cleanText(error, MAX_ERROR_COLS) } : { key: given.key, at: started, rows });

    return error ? 1 : 0;
  } finally {
    if (held !== undefined) deps.release(id, held);
  }
}

/** A stream read as text, at most `maxBytes` of it; `stop` ends the read early and keeps what came. */
interface Collected {
  done: Promise<string>;
  stop: () => void;
}

function collect(stream: ReadableStream<Uint8Array>, maxBytes: number): Collected {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;

  const done = (async () => {
    try {
      for (let chunk = await reader.read(); !chunk.done; chunk = await reader.read()) {
        if (size < maxBytes) chunks.push(chunk.value.subarray(0, maxBytes - size));
        size += chunk.value.byteLength;
      }
    } catch {
      // stopped, or the pipe broke: what came is kept
    }

    return Buffer.concat(chunks).toString("utf8");
  })();

  return { done, stop: () => void reader.cancel().catch(() => undefined) };
}

/**
 * Run `spec.run` with `sh -c` in the root, `stdin` on its standard input. The command leads a process group of its own, so
 * its time limit stops everything it started. Its output is read until it exits, then for at most `DRAIN_MS`: a process it
 * left running in the background is not waited for.
 */
export async function execDecorator(spec: DecoratorSpec, stdin: string, cwd: string = root()): Promise<Ran> {
  // the run belongs to no workspace, whichever sidebar started it
  const inherited = Object.fromEntries(Object.entries(process.env).filter(([name]) => name !== "OVERBRIDGE_NAME"));
  const env = { ...inherited, OVERBRIDGE_ROOT: root(), OVERBRIDGE_SELF: selfCommand().join(" "), OVERBRIDGE_DECORATOR: spec.id };
  const proc = Bun.spawn({ cmd: ["sh", "-c", spec.run], cwd, stdin: new Blob([stdin]), stdout: "pipe", stderr: "pipe", env, detached: true });
  const out = collect(proc.stdout, MAX_OUTPUT_BYTES);
  const err = collect(proc.stderr, MAX_STDERR_BYTES);
  const code = await bounded(proc, spec.timeoutSeconds * 1000);

  const drain = setTimeout(() => {
    out.stop();
    err.stop();
  }, DRAIN_MS);

  const [stdout, stderr] = await Promise.all([out.done, err.done]);
  clearTimeout(drain);

  return { code, stdout, stderr };
}

function readInputFile(id: string): InputFile | undefined {
  return cachedRead(inputFile(id), parseInputFile);
}

export const realRunDeps = (): RunDeps => ({
  specs: () => loadRootLayers().decorators ?? [],
  readInput: readInputFile,
  read: (id) => readRecord(id),
  write: (id, record) => writeRecord(id, record),
  exec: (spec, stdin) => execDecorator(spec, stdin),
  claim: (spec, now, key) => claimRun(spec, now, key),
  release: (id, token) => releaseRun(id, token),
  now: Date.now,
});

/** `overbridge decorators refresh [id]`: ask for a run on the next sidebar poll, keeping the rows shown until it lands. */
export function refreshDecorators(id: string | undefined, specs: readonly DecoratorSpec[], now: number = Date.now(), mark: (id: string, at: number) => void = (d, at) => writeJsonAtomic(refreshFile(d), { at })): string[] {
  const picked = specs.filter((s) => id === undefined || s.id === id);

  if (!picked.length) throw new Error(id === undefined ? `no decorators in ${rootConfigPath()}` : `no decorator '${id}' in ${rootConfigPath()}`);

  return picked.map((s) => {
    // a run that is going now leaves the refresh standing: the next one is due once it ends
    mark(s.id, now);

    return `${s.id}: runs on the next sidebar poll`;
  });
}

/** `overbridge decorators ls`: each decorator's last run, rows and error. */
export function listDecorators(specs: readonly DecoratorSpec[], read: (id: string) => DecorRecord | undefined = readRecord, now = Date.now(), refreshAt: (id: string) => number | undefined = readRefresh): string[] {
  if (!specs.length) return [`no decorators in ${rootConfigPath()}`];

  return specs.map((s) => {
    const r = read(s.id);
    const asked = refreshAt(s.id);

    if (!r) return `${s.id}  ${asked === undefined ? "never ran" : "refresh asked"}`;
    const when = asked !== undefined && asked >= r.at ? "refresh asked" : `ran ${Math.max(0, Math.round((now - r.at) / 1000))}s ago`;
    const rows = Object.keys(r.rows).length;

    return `${s.id}  ${when}  ${rows} row${rows === 1 ? "" : "s"}${r.error ? `  error: ${r.error}` : ""}`;
  });
}

export const DECORATORS_USAGE = "usage: overbridge decorators ls | refresh [id] | run <id> [--token <t>]";

/** `overbridge decorators ls | refresh [id] | run <id> [--token <t>]`. An id that is not a decorator id never reaches a path. */
export async function decoratorsCommand(args: readonly string[]): Promise<number> {
  const [action, id, flag, token] = args;

  if (id !== undefined && !DECORATOR_ID_RE.test(id)) {
    console.error(`overbridge decorators: not a decorator id: ${id}`);

    return 2;
  }

  if (action === "run" && id && (flag === undefined || (flag === "--token" && token))) return runDecorator(id, token);

  if (action === "refresh" && flag === undefined) {
    for (const line of refreshDecorators(id, loadRootLayers().decorators ?? [])) console.log(line);

    return 0;
  }

  if ((action === "ls" || action === undefined) && id === undefined) {
    for (const line of listDecorators(loadRootLayers().decorators ?? [])) console.log(line);

    return 0;
  }

  console.error(DECORATORS_USAGE);

  return 2;
}
