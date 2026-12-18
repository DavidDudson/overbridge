import { mkdirSync, readdirSync, rmdirSync, rmSync, statSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import { type DecoratorStdin, type ListDecor, listDecor } from "./decor-lists";
import {
  cleanText,
  decorError,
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
  listsOf,
  runDue,
  specsFor,
  type Started,
} from "./decorators";
import { isJsonNumber, isJsonObject, isJsonString, type JsonValue } from "./json";
import { cachedRead } from "./gauge";
import { metaDir, root, selfCommand } from "./paths";
import { pidAlive } from "./proc";
import { writeJsonAtomic } from "./progress-facts";
import { cachedRootLayers, DECORATOR_ID_RE, DECORATOR_LISTS, type DecoratorList, type DecoratorSpec, isDecoratorList, loadRootLayers, resetRootLayersCache, rootConfigPath } from "./project-config";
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

/**
 * The name of a decorator's run for one list, which its record, input, start stamp and lock files take: the id for the
 * sidebar's workspaces (the files a decorator had before it could name lists), `<id>@<list>` for the others. An id cannot
 * hold `@`, so no run's name is another's.
 */
export const runName = (id: string, list: DecoratorList): string => (list === "workspaces" ? id : `${id}@${list}`);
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

export const realDecorateDeps: DecorateDeps = {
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

/** A finished decorator command. */
export interface Ran {
  code: number;
  stdout: string;
  stderr: string;
}

/** The input a run was handed: its key, and the rows as written (the sidebar's cards are checked, a list's are passed on). */
export interface RunInput {
  key: string;
  input: DecoratorStdin;
}

/** What `overbridge decorators run` reads and writes, by run name (`runName`). Injectable, so tests run no command. */
export interface RunDeps {
  specs: () => readonly DecoratorSpec[];
  readInput: (name: string, list: DecoratorList) => RunInput | undefined;
  read: (name: string) => DecorRecord | undefined;
  write: (name: string, record: DecorRecord) => void;
  exec: (spec: DecoratorSpec, stdin: string, list: DecoratorList) => Promise<Ran>;
  claim: (spec: DecoratorSpec, now: number, key: string, name: string) => string | undefined;
  release: (name: string, token: string) => void;
  now: () => number;
}

const firstLine = (text: string): string => text.trim().split("\n")[0]!.trim();

/** Why a run failed, in one line, or undefined when it worked. */
function failureOf(spec: DecoratorSpec, ran: Ran): string | undefined {
  if (ran.code === TIMED_OUT_CODE) return `timed out after ${spec.timeoutSeconds}s`;

  if (ran.code !== 0) return `exited ${ran.code}${firstLine(ran.stderr) ? `: ${firstLine(ran.stderr)}` : ""}`;

  return undefined;
}

/** What a run needs once its decorator and input are found. */
interface RunTarget {
  spec: DecoratorSpec;
  given: RunInput;
  name: string;
  list: DecoratorList;
  started: number;
}

/** The decorator `id` and the input its run was handed; prints why and returns undefined when either is missing. */
function resolveRun(id: string, name: string, list: DecoratorList, deps: RunDeps): { spec: DecoratorSpec; given: RunInput } | undefined {
  const spec = deps.specs().find((s) => s.id === id);

  if (!spec) {
    console.error(`overbridge decorators: no decorator '${id}' in ${rootConfigPath()}`);

    return undefined;
  }

  if (!specsFor(list, [spec]).length) {
    console.error(`overbridge decorators: '${id}' does not decorate the ${list} list`);

    return undefined;
  }

  const given = deps.readInput(name, list);

  if (!given) {
    console.error(`overbridge decorators: no input for '${name}' yet; the pane showing the ${list} writes it when the decorator is due`);

    return undefined;
  }

  return { spec, given };
}

/** Run the decorator and record its rows, or why it failed with the last good rows kept. Returns the exit code. */
async function execAndRecord(deps: RunDeps, target: RunTarget): Promise<number> {
  const { spec, given, name, list, started } = target;
  let error: string | undefined;
  let rows = deps.read(name)?.rows ?? {};

  try {
    const ran = await deps.exec(spec, JSON.stringify(given.input), list);
    error = failureOf(spec, ran);

    if (!error) {
      const parsed = parseDecoratorOutput(ran.stdout);

      if ("error" in parsed) error = parsed.error;
      else rows = parsed.rows;
    }
  } catch (e) {
    error = `could not run: ${errorMessage(e)}`;
  }

  deps.write(name, error ? { key: given.key, at: started, rows, error: cleanText(error, MAX_ERROR_COLS) } : { key: given.key, at: started, rows });

  return error ? 1 : 0;
}

/**
 * `overbridge decorators run <id> [--list <list>] [--token <t>]`: run the decorator on the input the pane showing `list`
 * wrote and record the rows. A failed run records why and keeps the last good rows. `token` is the claim of the pane that
 * started it; a run started by hand claims the lock itself, and refuses while another run holds it. The lock is released
 * whatever happens. Returns the exit code.
 */
export async function runDecorator(id: string, token: string | undefined, deps: RunDeps = realRunDeps(), list: DecoratorList = "workspaces"): Promise<number> {
  const name = runName(id, list);
  let held = token;

  try {
    const found = resolveRun(id, name, list, deps);

    if (!found) return 1;
    const started = deps.now();
    held ??= deps.claim(found.spec, started, found.given.key, name);

    if (held === undefined) {
      console.error(`overbridge decorators: '${name}' is running already`);

      return 1;
    }

    return await execAndRecord(deps, { ...found, name, list, started });
  } finally {
    if (held !== undefined) deps.release(name, held);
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
export async function execDecorator(spec: DecoratorSpec, stdin: string, cwd: string = root(), list: DecoratorList = "workspaces"): Promise<Ran> {
  // the run belongs to no workspace, whichever sidebar started it
  const inherited = Object.fromEntries(Object.entries(process.env).filter(([name]) => name !== "OVERBRIDGE_NAME"));
  // one command can serve several lists: the list tells it which rows it was handed
  const env = { ...inherited, OVERBRIDGE_ROOT: root(), OVERBRIDGE_SELF: selfCommand().join(" "), OVERBRIDGE_DECORATOR: spec.id, OVERBRIDGE_DECORATOR_LIST: list };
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

/** A list's input file: `{ key, input }` with the rows as the pane wrote them. */
export const parseListInputFile = (raw: JsonValue): RunInput | undefined => (isJsonObject(raw) && isJsonString(raw.key) && isJsonObject(raw.input) ? { key: raw.key, input: raw.input } : undefined);

/** A run's input: the sidebar's cards are read back field by field (`parseInputFile`), a list's rows as written. */
function readInputFile(name: string, list: DecoratorList): RunInput | undefined {
  const parsed: InputFile | RunInput | undefined = list === "workspaces" ? cachedRead(inputFile(name), parseInputFile) : cachedRead(inputFile(name), parseListInputFile);

  return parsed;
}

export const realRunDeps = (): RunDeps => ({
  specs: () => loadRootLayers().decorators ?? [],
  readInput: readInputFile,
  read: (name) => readRecord(name),
  write: (name, record) => writeRecord(name, record),
  exec: (spec, stdin, list) => execDecorator(spec, stdin, undefined, list),
  claim: (spec, now, key, name) => claimRun(spec, now, key, { name }),
  release: (name, token) => releaseRun(name, token),
  now: Date.now,
});

/** `overbridge decorators refresh [id]`: ask for a run of every list it decorates on the next poll of the pane showing it, keeping the rows shown until it lands. */
export function refreshDecorators(id: string | undefined, specs: readonly DecoratorSpec[], now: number = Date.now(), mark: (id: string, at: number) => void = (d, at) => writeJsonAtomic(refreshFile(d), { at })): string[] {
  const picked = specs.filter((s) => id === undefined || s.id === id);

  if (!picked.length) throw new Error(id === undefined ? `no decorators in ${rootConfigPath()}` : `no decorator '${id}' in ${rootConfigPath()}`);

  return picked.map((s) => {
    // a run that is going now leaves the refresh standing: the next one is due once it ends
    mark(s.id, now);

    return `${s.id}: runs on the next ${listsOf(s).map((l) => LIST_PANE[l]).join(", ")} poll`;
  });
}

/** The pane whose poll runs a decorator for each list. */
const LIST_PANE: Record<DecoratorList, string> = { workspaces: "sidebar", tickets: "Tickets", prs: "Pull Requests" };

/** `overbridge decorators ls`: each decorator's last run, rows and error, one line per list it decorates (`<id>@<list>` past the first). */
export function listDecorators(specs: readonly DecoratorSpec[], read: (name: string) => DecorRecord | undefined = readRecord, now = Date.now(), refreshAt: (id: string) => number | undefined = readRefresh): string[] {
  if (!specs.length) return [`no decorators in ${rootConfigPath()}`];

  return specs.flatMap((s) =>
    listsOf(s).map((list) => {
      const name = runName(s.id, list);
      const r = read(name);
      const asked = refreshAt(s.id);

      if (!r) return `${name}  ${asked === undefined ? "never ran" : "refresh asked"}`;
      const when = asked !== undefined && asked >= r.at ? "refresh asked" : `ran ${Math.max(0, Math.round((now - r.at) / 1000))}s ago`;
      const rows = Object.keys(r.rows).length;

      return `${name}  ${when}  ${rows} row${rows === 1 ? "" : "s"}${r.error ? `  error: ${r.error}` : ""}`;
    }),
  );
}

export const DECORATORS_USAGE = `usage: overbridge decorators ls | refresh [id] | run <id> [--list ${DECORATOR_LISTS.join("|")}] [--token <t>]`;

/** `run`'s options after the id: `--list <list>` and `--token <t>`, each at most once; undefined when anything else is there. */
export function runOptions(rest: readonly string[]): { list: DecoratorList; token?: string } | undefined {
  let list: DecoratorList | undefined;
  let token: string | undefined;

  for (let i = 0; i < rest.length; i += 2) {
    const [flag, value] = [rest[i], rest[i + 1]];

    if (!value) return undefined;

    if (flag === "--list" && list === undefined && isDecoratorList(value)) list = value;
    else if (flag === "--token" && token === undefined) token = value;
    else return undefined;
  }

  return token === undefined ? { list: list ?? "workspaces" } : { list: list ?? "workspaces", token };
}

/** `overbridge decorators ls | refresh [id] | run <id> [--list <list>] [--token <t>]`. An id that is not a decorator id never reaches a path. */
export async function decoratorsCommand(args: readonly string[]): Promise<number> {
  const [action, id, flag] = args;

  if (id !== undefined && !DECORATOR_ID_RE.test(id)) {
    console.error(`overbridge decorators: not a decorator id: ${id}`);

    return 2;
  }

  const options = action === "run" && id ? runOptions(args.slice(2)) : undefined;

  if (options) return runDecorator(id!, options.token, undefined, options.list);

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
