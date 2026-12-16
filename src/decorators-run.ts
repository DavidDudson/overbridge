import { mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import { type DecorInput, type DecorRecord, type InputFile, inputKey, isDue, MAX_OUTPUT_BYTES, parseDecoratorOutput, parseInputFile, parseRecord } from "./decorators";
import { parseJson } from "./json";
import { cachedRead } from "./gauge";
import { metaDir, root, selfCommand } from "./paths";
import { type DecoratorSpec, loadRootLayers, rootConfigPath } from "./project-config";
import { errorMessage, spawnCwd } from "./util";

/**
 * The I/O of decorators (`src/decorators.ts`). A sidebar that has gathered its cards asks `decorateTick` which decorators
 * are due; for each it takes the decorator's lock (one run at a time across every sidebar), writes the input it gathered
 * and starts `overbridge decorators run <id>` detached and bounded, so the pane never waits. The child runs the command and
 * writes `<meta>/decorators/<id>.json`, which every sidebar reads. With no decorators configured, nothing here runs.
 */

/** The root config is read at most this often for the decorators list, as the working hours are. */
const SPECS_CACHE_MS = 30_000;

/** A lock older than its decorator's time limit plus this was left by a run that died: it is taken over. */
const STALE_LOCK_MARGIN_MS = 30_000;

/** The detached run's own limit: the decorator's, plus time to start and to write its record. */
const RUN_MARGIN_MS = 15_000;

export const decoratorsDir = (meta = metaDir()) => join(meta, "decorators");
export const recordFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.json`);
export const inputFile = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.input.json`);
export const lockDir = (id: string, meta = metaDir()) => join(decoratorsDir(meta), `${id}.lock`);

let cachedSpecs: { at: number; specs: readonly DecoratorSpec[] } | undefined;

/** The root config's decorators, re-read every `SPECS_CACHE_MS`; none when the config is missing or broken. */
export function configuredDecorators(now: () => number = Date.now): readonly DecoratorSpec[] {
  const at = now();

  if (cachedSpecs === undefined || at - cachedSpecs.at > SPECS_CACHE_MS || at < cachedSpecs.at) {
    let specs: readonly DecoratorSpec[] = [];

    try {
      specs = loadRootLayers().decorators ?? [];
    } catch {
      // a broken root config is reported by every other reader of it; the cards just go undecorated
    }

    cachedSpecs = { at, specs };
  }

  return cachedSpecs.specs;
}

/** Forget the cached decorators list (tests). */
export function resetDecoratorsCache(): void {
  cachedSpecs = undefined;
}

/** Write `value` as JSON by rename, so a reader never sees half a file. */
function writeJsonAtomic(file: string, value: DecorRecord | InputFile): void {
  mkdirSync(dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.${randomUUID()}.tmp`;
  writeFileSync(tmp, `${JSON.stringify(value)}\n`);
  renameSync(tmp, file);
}

/** A decorator's record, read through the mtime cache, so an unchanged file is not parsed again on every poll. */
export const readRecord = (id: string, meta = metaDir()): DecorRecord | undefined => cachedRead(recordFile(id, meta), parseRecord);

export const writeRecord = (id: string, record: DecorRecord, meta = metaDir()): void => writeJsonAtomic(recordFile(id, meta), record);

/**
 * Take `spec`'s run lock: a directory, whose `mkdir` is atomic, so of several sidebars polling at once one wins.
 * A lock older than the decorator's limit plus `STALE_LOCK_MARGIN_MS` was left by a run that died, and is taken over.
 */
export function claimRun(spec: DecoratorSpec, now: number, meta = metaDir()): boolean {
  const dir = lockDir(spec.id, meta);
  mkdirSync(dirname(dir), { recursive: true });

  try {
    mkdirSync(dir);

    return true;
  } catch {
    // held: take it over only when its holder must be gone
  }

  try {
    if (now - statSync(dir).mtimeMs < spec.timeoutSeconds * 1000 + RUN_MARGIN_MS + STALE_LOCK_MARGIN_MS) return false;
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(dir);

    return true;
  } catch {
    return false;
  }
}

export const releaseRun = (id: string, meta = metaDir()): void => rmSync(lockDir(id, meta), { recursive: true, force: true });

/** Hand `input` to a detached, bounded `overbridge decorators run <id>`; the lock is released when it cannot start. */
export function startRun(spec: DecoratorSpec, key: string, input: DecorInput, meta = metaDir()): void {
  try {
    writeJsonAtomic(inputFile(spec.id, meta), { key, input });
    const proc = Bun.spawn({ cmd: [...selfCommand(), "decorators", "run", spec.id], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });
    void bounded(proc, spec.timeoutSeconds * 1000 + RUN_MARGIN_MS);
    proc.unref();
  } catch (e) {
    releaseRun(spec.id, meta);
    throw e;
  }
}

/** What a sidebar's decorate turn reads and starts. Injectable, so tests start nothing. */
export interface DecorateDeps {
  read: (id: string) => DecorRecord | undefined;
  claim: (spec: DecoratorSpec, now: number) => boolean;
  start: (spec: DecoratorSpec, key: string, input: DecorInput) => void;
  now: () => number;
}

export const realDecorateDeps: DecorateDeps = { read: (id) => readRecord(id), claim: (spec, now) => claimRun(spec, now), start: (spec, key, input) => startRun(spec, key, input), now: Date.now };

/**
 * One sidebar poll's decorators: start each one that is due (and whose lock this sidebar won) on `input`, and return every
 * record as it is now. A run started now shows on a later poll, once its record is written.
 */
export function decorateTick(specs: readonly DecoratorSpec[], input: DecorInput, deps: DecorateDeps = realDecorateDeps): Map<string, DecorRecord | undefined> {
  const records = new Map<string, DecorRecord | undefined>();
  const now = deps.now();
  const key = inputKey(input);

  for (const spec of specs) {
    const record = deps.read(spec.id);
    records.set(spec.id, record);

    if (isDue(record, key, now, spec.refreshSeconds * 1000) && deps.claim(spec, now)) deps.start(spec, key, input);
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
  release: (id: string) => void;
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
 * `overbridge decorators run <id>`: run the decorator on the input its sidebar wrote and record the rows. A failed run
 * records why and keeps the last good rows. The lock is released whatever happens. Returns the exit code.
 */
export async function runDecorator(id: string, deps: RunDeps = realRunDeps()): Promise<number> {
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
    const last = deps.read(id);
    let error: string | undefined;
    let rows = last?.rows ?? {};

    try {
      const ran = await deps.exec(spec, JSON.stringify(given.input));
      error = failureOf(spec, ran);

      if (!error) {
        const parsed = parseDecoratorOutput(ran.stdout.slice(0, MAX_OUTPUT_BYTES));

        if ("error" in parsed) error = parsed.error;
        else rows = parsed.rows;
      }
    } catch (e) {
      error = `could not run: ${errorMessage(e)}`;
    }

    deps.write(id, error ? { key: given.key, at: started, rows, error } : { key: given.key, at: started, rows });

    return error ? 1 : 0;
  } finally {
    deps.release(id);
  }
}

/** Run `spec.run` with `sh -c` in the root, `stdin` on its standard input, bounded by its time limit. */
async function execDecorator(spec: DecoratorSpec, stdin: string): Promise<Ran> {
  // the run belongs to no workspace, whichever sidebar started it
  const inherited = Object.fromEntries(Object.entries(process.env).filter(([name]) => name !== "OVERBRIDGE_NAME"));
  const env = { ...inherited, OVERBRIDGE_ROOT: root(), OVERBRIDGE_SELF: selfCommand().join(" "), OVERBRIDGE_DECORATOR: spec.id };
  const proc = Bun.spawn({ cmd: ["sh", "-c", spec.run], cwd: root(), stdin: new Blob([stdin]), stdout: "pipe", stderr: "pipe", env });
  const [code, stdout, stderr] = await Promise.all([bounded(proc, spec.timeoutSeconds * 1000), new Response(proc.stdout).text(), new Response(proc.stderr).text()]);

  return { code, stdout, stderr };
}

function readInputFile(id: string): InputFile | undefined {
  try {
    return parseInputFile(parseJson(readFileSync(inputFile(id), "utf8")));
  } catch {
    return undefined;
  }
}

export const realRunDeps = (): RunDeps => ({
  specs: () => loadRootLayers().decorators ?? [],
  readInput: readInputFile,
  read: (id) => readRecord(id),
  write: (id, record) => writeRecord(id, record),
  exec: execDecorator,
  release: (id) => releaseRun(id),
  now: Date.now,
});

/** `overbridge decorators refresh [id]`: ask for a run on the next sidebar poll, keeping the rows shown until it lands. */
export function refreshDecorators(id: string | undefined, specs: readonly DecoratorSpec[], read: (id: string) => DecorRecord | undefined = readRecord, write: (id: string, r: DecorRecord) => void = writeRecord): string[] {
  const picked = specs.filter((s) => id === undefined || s.id === id);

  if (!picked.length) throw new Error(id === undefined ? `no decorators in ${rootConfigPath()}` : `no decorator '${id}' in ${rootConfigPath()}`);

  return picked.map((s) => {
    const record = read(s.id);

    if (record) write(s.id, { ...record, at: 0 });

    return `${s.id}: runs on the next sidebar poll`;
  });
}

/** `overbridge decorators ls`: each decorator's last run, rows and error. */
export function listDecorators(specs: readonly DecoratorSpec[], read: (id: string) => DecorRecord | undefined = readRecord, now = Date.now()): string[] {
  if (!specs.length) return [`no decorators in ${rootConfigPath()}`];

  return specs.map((s) => {
    const r = read(s.id);

    if (!r) return `${s.id}  never ran`;
    const when = r.at === 0 ? "refresh asked" : `ran ${Math.max(0, Math.round((now - r.at) / 1000))}s ago`;
    const rows = Object.keys(r.rows).length;

    return `${s.id}  ${when}  ${rows} row${rows === 1 ? "" : "s"}${r.error ? `  error: ${r.error}` : ""}`;
  });
}

export const DECORATORS_USAGE = "usage: overbridge decorators ls | refresh [id] | run <id>";

/** `overbridge decorators ls | refresh [id] | run <id>`. */
export async function decoratorsCommand(args: readonly string[]): Promise<number> {
  const [action, id] = args;

  if (action === "run" && id) return runDecorator(id);

  const specs = loadRootLayers().decorators ?? [];

  if (action === "refresh") {
    for (const line of refreshDecorators(id, specs)) console.log(line);

    return 0;
  }

  if (action === "ls" || action === undefined) {
    for (const line of listDecorators(specs)) console.log(line);

    return 0;
  }

  console.error(DECORATORS_USAGE);

  return 2;
}
