import { createHash } from "node:crypto";
import type { JsonValue } from "./json";
import { redactOutput } from "./request-redact";

// Engine logs: leveled, one JSON line per event, buffered append, size-capped rotation and retention. Pure but for the injected
// `LogFs`/clock, so tests use fakes. Imports `request-redact.ts` (no imports) only, and never throws: a log that cannot be written is dropped.

export const LOG_LEVELS = ["error", "warn", "info", "debug"] as const;

export type LogLevel = (typeof LOG_LEVELS)[number];

const RANK: Record<LogLevel, number> = { error: 0, warn: 1, info: 2, debug: 3 };

export const isLogLevel = (value: unknown): value is LogLevel => LOG_LEVELS.some((l) => l === value);

/** The root `logs` block. */
export interface LogConfig {
  level: LogLevel;
  /** Bytes one file may reach before the next line starts a new one. */
  maxSize: number;
  /** Files kept per component, newest first. */
  maxFiles: number;
  /** Bytes all logs together may hold; the oldest files go first. */
  maxTotal: number;
  /** Milliseconds a file is kept after its last write. */
  maxAge: number;
}

export const MB = 1024 * 1024;

const DAY_MS = 24 * 60 * 60 * 1000;

export const defaultLogConfig = (): LogConfig => ({ level: "info", maxSize: 5 * MB, maxFiles: 5, maxTotal: 200 * MB, maxAge: 14 * DAY_MS });

/** `5MB`, `512k`, `1g` or a bare byte count, as bytes; undefined when it is none of those. */
export function parseBytes(value: JsonValue | undefined): number | undefined {
  const m = /^(\d+(?:\.\d+)?)\s*(b|k|kb|m|mb|g|gb)?$/i.exec(String(value).trim());

  if (!m?.[1]) return undefined;
  const unit = (m[2] ?? "b").toLowerCase();
  const factor = unit.startsWith("g") ? 1024 * MB : unit.startsWith("m") ? MB : unit.startsWith("k") ? 1024 : 1;
  const bytes = Math.floor(Number(m[1]) * factor);

  return bytes > 0 ? bytes : undefined;
}

/** `14d`, `12h`, `90m` or a bare number of days, as ms; undefined when it is none of those. */
export function parseAge(value: JsonValue | undefined): number | undefined {
  const m = /^(\d+(?:\.\d+)?)\s*(d|h|m)?$/i.exec(String(value).trim());

  if (!m?.[1]) return undefined;
  const unit = (m[2] ?? "d").toLowerCase();
  const ms = Number(m[1]) * (unit === "h" ? 3_600_000 : unit === "m" ? 60_000 : DAY_MS);

  return ms > 0 ? ms : undefined;
}

/** A whole number of at least 1 (`max-files`); undefined when the value is anything else. */
export function parseCount(value: JsonValue | undefined): number | undefined {
  const n = /^\d+$/.test(String(value).trim()) ? Number(value) : 0;

  return n >= 1 ? n : undefined;
}

/** Whatever a `catch` or a rejected promise hands over: any value, `null` and `undefined` included. */
export type Thrown = NonNullable<unknown> | null | undefined;

/** The operation that failed: never a command's text, only its program and the shape of its arguments. */
export interface LogOp {
  /** The program, or the name of the internal operation. */
  cmd?: string;
  /** `argvClass`: subcommand and flag names, other words collapsed. */
  argv?: string;
  exit?: number | null;
  ms?: number;
  timeout?: boolean;
}

export interface LogError {
  message: string;
  stack?: string;
}

interface LogEntry {
  ts: string;
  level: LogLevel;
  component: string;
  ws?: string;
  pid: number;
  session: string;
  build: string;
  msg: string;
  err?: LogError;
  op?: LogOp;
}

const MAX_MSG = 2000;

const MAX_STACK = 4000;

const clean = (text: string, max: number): string => redactOutput(text).slice(0, max);

/** The program and the shape of an argv: the program, a leading subcommand word, flag names (never their values), other words as `A`. */
export function argvClass(argv: readonly string[]): string {
  const [program = "", ...rest] = argv;
  const out = [program.split("/").pop() ?? program];

  for (const [i, word] of rest.entries()) {
    if (word.startsWith("-")) out.push(word.split("=")[0] ?? word);
    else if (i === 0 && /^[a-z][a-z-]{0,24}$/.test(word)) out.push(word);
    else if (out[out.length - 1] !== "A") out.push("A");
  }

  return out.join(" ").slice(0, 200);
}

/** An Error, or anything thrown, as a redacted message and stack. */
export function describeError(err: Thrown): LogError {
  if (err instanceof Error) {
    const described: LogError = { message: clean(err.message, MAX_MSG) };

    if (err.stack) described.stack = clean(err.stack, MAX_STACK);

    return described;
  }

  let text = String(err);

  try {
    if (err instanceof Object) text = JSON.stringify(err) ?? text;
  } catch {
    // a circular object keeps its String() form
  }

  return { message: clean(text, MAX_MSG) };
}

/** One line of the log file. */
const formatLine = (entry: LogEntry): string => JSON.stringify(entry) + "\n";

/** The first stack frame as `function file` with no line numbers or directories, so a rebuild does not change it. */
export function topFrame(stack: string | undefined): string {
  const frame = stack?.split("\n").find((l) => /^\s*at /.test(l));

  if (!frame) return "";
  const m = /^\s*at (?:(.*?) \()?(.*?)(?::\d+)*\)?$/.exec(frame);
  const fn = m?.[1] ?? "";
  const file = (m?.[2] ?? "").split("/").pop() ?? "";

  return `${fn} ${file}`.trim();
}

/** A message with paths, hashes and numbers collapsed, so two failures of one cause share it. */
const normalizeMessage = (text: string): string =>
  text
    .replace(/(?<![\w<>])(?:~|\.{1,2})?\/[\w.@~+-][^\s'"`),;:]*/g, "<path>")
    .replace(/\b[0-9a-f]{7,40}\b/g, "<hash>")
    .replace(/\b\d+\b/g, "<n>")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 300);

/** A stable id for one cause of failure: component, normalised message, top frame. */
export const fingerprint = (component: string, err: LogError): string =>
  createHash("sha1").update(`${component}\n${normalizeMessage(err.message)}\n${topFrame(err.stack)}`).digest("hex").slice(0, 12);

/** The file-system calls a logger makes. */
export interface LogFs {
  mkdir(dir: string): void;
  /** Append without blocking. Rejects on failure. */
  append(path: string, data: string): Promise<void>;
  /** Append at exit, when nothing async can finish. */
  appendSync(path: string, data: string): void;
  size(path: string): number;
  list(dir: string): LogFile[];
  remove(path: string): void;
}

export interface LogFile {
  path: string;
  /** The component the name starts with. */
  component: string;
  bytes: number;
  /** Last write, epoch ms. */
  mtimeMs: number;
}

/** A log file's name: `<component>.<session>.<seq>.log`. */
const logFileName = (component: string, session: string, seq: number): string => `${component}.${session}.${seq}.log`;

/** The component of a file name made by `logFileName`. */
export const componentOfFile = (name: string): string | undefined => /^(.+?)\.[^.]+\.\d+\.log$/.exec(name)?.[1];

/** A log file written within this long is treated as open by a live process. */
const LIVE_MS = 10 * 60 * 1000;

/**
 * The files to delete: older than `maxAge`, then past `maxFiles` per component (oldest first), then oldest first until the
 * total is within `maxTotal`. `keep` (a process's open files) is never chosen.
 */
export function planRetention(files: readonly LogFile[], cfg: LogConfig, now: number, own: ReadonlySet<string> = new Set()): string[] {
  const doomed = new Set<string>();
  // a file written lately may belong to another live process (every sidebar and pane shares a component): only age removes a stale one
  const keep = { has: (path: string) => own.has(path) || now - (files.find((f) => f.path === path)?.mtimeMs ?? 0) < LIVE_MS };
  const alive = () => files.filter((f) => !doomed.has(f.path));

  for (const f of files) if (!keep.has(f.path) && now - f.mtimeMs > cfg.maxAge) doomed.add(f.path);

  const byComponent = new Map<string, LogFile[]>();

  for (const f of alive()) byComponent.set(f.component, [...(byComponent.get(f.component) ?? []), f]);

  for (const list of byComponent.values()) {
    const newestFirst = [...list].sort((a, b) => b.mtimeMs - a.mtimeMs);

    for (const f of newestFirst.slice(cfg.maxFiles)) if (!keep.has(f.path)) doomed.add(f.path);
  }

  let total = alive().reduce((n, f) => n + f.bytes, 0);

  for (const f of [...alive()].sort((a, b) => a.mtimeMs - b.mtimeMs)) {
    if (total <= cfg.maxTotal) break;

    if (keep.has(f.path)) continue;
    doomed.add(f.path);
    total -= f.bytes;
  }

  return [...doomed];
}

export interface LoggerDeps {
  fs: LogFs;
  now: () => number;
  /** Runs `fn` after `ms` without keeping the process alive. */
  later: (fn: () => void, ms: number) => void;
  dir: string;
  config: () => LogConfig;
  component: string;
  ws?: string;
  pid: number;
  session: string;
  build: string;
}

/** How long lines wait in memory before one append. */
const FLUSH_MS = 200;

/** A buffer past this many bytes is written at once. */
const FLUSH_BYTES = 64 * 1024;

/** Lines held when appends keep failing; the oldest are dropped past it. */
const MAX_PENDING_BYTES = 1024 * 1024;

export interface Logger {
  error(msg: string, extra?: LogExtra): void;
  warn(msg: string, extra?: LogExtra): void;
  info(msg: string, extra?: LogExtra): void;
  debug(msg: string, extra?: LogExtra): void;
  /** Writes the buffer now, synchronously. For exit. */
  flush(): void;
  /** Files this logger writes, so retention leaves them alone. */
  files(): string[];
  /** Deletes what retention says, once. */
  prune(): void;
}

export interface LogExtra {
  err?: Thrown;
  op?: LogOp;
  ws?: string;
}

/** The lines waiting for a file, and the files they go to: a file takes lines up to the size cap, then the next starts. */
interface LogBuffer {
  opened: Set<string>;
  push(line: string): void;
  take(): { path: string; data: string } | undefined;
  hasPending(): boolean;
  full(): boolean;
  clear(): void;
}

function createBuffer(deps: LoggerDeps): LogBuffer {
  let seq = 0;
  let path = "";
  let size = 0;
  let pending: string[] = [];
  let pendingBytes = 0;
  const opened = new Set<string>();

  const open = (): string => {
    seq += 1;
    path = `${deps.dir}/${logFileName(deps.component, deps.session, seq)}`;
    size = 0;
    opened.add(path);

    return path;
  };

  const take = (): { path: string; data: string } | undefined => {
    if (!pending.length) return undefined;
    const max = deps.config().maxSize;
    let data = "";
    let used = 0;

    if (!path) open();

    // a file takes lines up to the cap; the next line starts a new one
    while (pending.length) {
      const line = pending[0] ?? "";

      if (size + used > 0 && size + used + line.length > max) {
        if (used > 0) break;
        open();
      }

      data += line;
      used += line.length;
      pending.shift();
      pendingBytes -= line.length;
    }

    size += used;

    return { path, data };
  };

  const drop = () => {
    while (pendingBytes > MAX_PENDING_BYTES && pending.length) pendingBytes -= pending.shift()?.length ?? 0;
  };

  return {
    opened,
    push(line) {
      pending.push(line);
      pendingBytes += line.length;
      drop();
    },
    take,
    hasPending: () => pending.length > 0,
    full: () => pendingBytes >= FLUSH_BYTES,
    clear() {
      pending = [];
      pendingBytes = 0;
    },
  };
}

function entryOf(deps: LoggerDeps, level: LogLevel, msg: string, extra?: LogExtra): LogEntry {
  const ws = extra?.ws ?? deps.ws;
  const entry: LogEntry = { ts: new Date(deps.now()).toISOString(), level, component: deps.component, pid: deps.pid, session: deps.session, build: deps.build, msg: clean(msg, MAX_MSG) };

  if (ws) entry.ws = ws;

  if (extra?.err !== undefined) entry.err = describeError(extra.err);

  if (extra?.op) entry.op = extra.op;

  return entry;
}

export function createLogger(deps: LoggerDeps): Logger {
  const buffer = createBuffer(deps);
  let scheduled = false;
  let writing = false;

  const pump = (): void => {
    scheduled = false;

    if (writing) return;
    const next = buffer.take();

    if (!next) return;
    writing = true;

    try {
      deps.fs.mkdir(deps.dir);
      deps.fs.append(next.path, next.data).then(
        () => {
          writing = false;

          if (buffer.hasPending()) pump();
        },
        () => {
          writing = false;
        },
      );
    } catch {
      writing = false;
    }
  };

  const schedule = () => {
    if (scheduled) return;
    scheduled = true;
    deps.later(pump, FLUSH_MS);
  };

  const write = (level: LogLevel, msg: string, extra?: LogExtra): void => {
    try {
      if (RANK[level] > RANK[deps.config().level]) return;
      buffer.push(formatLine(entryOf(deps, level, msg, extra)));

      if (buffer.full()) pump();
      else schedule();
    } catch {
      // a log never throws
    }
  };

  return {
    error: (m, e) => write("error", m, e),
    warn: (m, e) => write("warn", m, e),
    info: (m, e) => write("info", m, e),
    debug: (m, e) => write("debug", m, e),
    flush() {
      try {
        deps.fs.mkdir(deps.dir);
        let next = buffer.take();

        while (next) {
          deps.fs.appendSync(next.path, next.data);
          next = buffer.take();
        }
      } catch {
        buffer.clear();
      }
    },
    files: () => [...buffer.opened],
    prune() {
      try {
        const keep = new Set(buffer.opened);

        for (const f of planRetention(deps.fs.list(deps.dir), deps.config(), deps.now(), keep)) deps.fs.remove(f);
      } catch {
        // retention is best effort
      }
    },
  };
}
