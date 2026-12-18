import { type EngineErrorRecord, fileStore, type HistoryStore } from "./history";
import { describeError, fingerprint, type LogError, type LogExtra, type LogOp, type Thrown, topFrame } from "./log";
import { engineLog, flushLogs, registerErrorSink } from "./log-run";
import { metaDir } from "./paths";
import { join } from "node:path";

// `reportError`: the one place the engine says that something it caught or crashed on went wrong. It writes the log line and a compact,
// deduplicated record for the Stats errors view. It never throws and never blocks.

/** The key the engine's errors are kept under in their store. */
export const ENGINE_KEY = "@engine";

const engineErrorDir = () => join(metaDir(), "engine-errors");

/** The engine's errors, in a folder of their own so they do not show as a workspace's history. */
export const engineErrorStore = (dir = engineErrorDir()): HistoryStore => fileStore(dir, 2 * 1024 * 1024);

/** A fingerprint is written at once the first time, then at most this often with the count since. */
export const ERROR_WINDOW_MS = 60_000;

export interface ErrorContext {
  ws?: string;
  op?: LogOp;
  /** What was being done, when the message alone does not say. */
  what?: string;
  /** The process is going down. */
  fatal?: boolean;
}

const UNREACHABLE = /error connecting to|dial tcp [^\s]+: (?:connect: )?(?:network is unreachable|connection refused|i\/o timeout)|could not resolve host|no such host|ENOTFOUND|ENETUNREACH|EHOSTUNREACH/i;

export const isUnreachable = (message: string): boolean => UNREACHABLE.test(message);

interface Held {
  record: EngineErrorRecord;
  unreachable: boolean;
  /** Occurrences not yet written. */
  unwritten: number;
  lastWrite: number;
  /** A trailing write is scheduled. */
  timer?: boolean;
}

export interface ReporterDeps {
  store: HistoryStore;
  now: () => number;
  /** Writes the log line. */
  log: (component: string, message: string, err: LogError, ctx: ErrorContext) => void;
  build: () => string;
  /** Runs `fn` after `ms` without keeping the process alive; repeats still held when a burst stops are written then. */
  later?: (fn: () => void, ms: number) => void;
}

export interface Reporter {
  report(component: string, err: Thrown, ctx?: ErrorContext): void;
  /** Writes counts still held back. */
  flush(): void;
}

const reported = new WeakSet<object>();

export function markReported<T>(err: T): T {
  if (err instanceof Object) {
    reported.add(err);
  }

  return err;
}

interface Occurrence {
  component: string;
  message: string;
  described: ReturnType<typeof describeError>;
  ctx: ErrorContext;
  at: number;
}

function writeHeld(deps: ReporterDeps, h: Held, at: number): void {
  if (!h.unreachable) {
    deps.store.append(ENGINE_KEY, { ...h.record, at, count: h.unwritten });
  }

  h.unwritten = 0;
  h.lastWrite = at;
}

function recordRepeat(deps: ReporterDeps, prior: Held, o: Occurrence): void {
  const { component, message, described, ctx, at } = o;
  prior.unwritten += 1;
  prior.record.at = at;

  if (ctx.ws) prior.record.ws = ctx.ws;

  if (ctx.fatal) {
    prior.unreachable = false;
  }

  // a loop logs and records once a window, with the count since the last line
  if (at - prior.lastWrite >= ERROR_WINDOW_MS || ctx.fatal) {
    deps.log(component, `${message} (x${prior.unwritten} since the last line)`, described, ctx);
    writeHeld(deps, prior, at);
  } else if (deps.later && !prior.timer) {
    prior.timer = true;
    deps.later(() => {
      prior.timer = false;

      if (prior.unwritten > 0) writeHeld(deps, prior, prior.record.at);
    }, ERROR_WINDOW_MS);
  }
}

function recordFirst(deps: ReporterDeps, fp: string, o: Occurrence): Held {
  const { component, message, described, ctx, at } = o;
  deps.log(component, message, described, ctx);
  const frame = topFrame(described.stack);

  const record: EngineErrorRecord = { kind: "engine-error", at, fp, component, message: message.slice(0, 300), count: 1, build: deps.build() };

  if (frame) record.frame = frame;

  if (described.stack) record.stack = described.stack;

  if (ctx.ws) record.ws = ctx.ws;

  if (ctx.op) record.op = ctx.op;

  if (ctx.fatal) record.fatal = true;

  const entry: Held = { record, unreachable: isUnreachable(message) && ctx.fatal !== true, unwritten: 1, lastWrite: 0 };

  return entry;
}

export function createReporter(deps: ReporterDeps): Reporter {
  const held = new Map<string, Held>();
  let busy = false;

  return {
    report(component, err, ctx = {}) {
      // a fatal report is never a duplicate: the crash handler must record an error that was first reported as nonfatal
      if (busy || (!ctx.fatal && err instanceof Object && reported.has(err))) {
        return;
      }

      markReported(err);
      busy = true;

      try {
        const described = describeError(err);
        const message = ctx.what ? `${ctx.what}: ${described.message}` : described.message;
        const fp = fingerprint(component, described);
        const occurrence: Occurrence = { component, message, described, ctx, at: deps.now() };
        const prior = held.get(fp);

        if (prior) recordRepeat(deps, prior, occurrence);
        else {
          const entry = recordFirst(deps, fp, occurrence);

          held.set(fp, entry);
          writeHeld(deps, entry, occurrence.at);
        }
      } catch {
        // reporting an error must never raise one
      } finally {
        busy = false;
      }
    },
    flush() {
      try {
        for (const h of held.values()) if (h.unwritten > 0) writeHeld(deps, h, h.record.at);
      } catch {
        // best effort
      }
    },
  };
}

let shared: Reporter | undefined;

/** What the logger is told about a failure: the described error rebuilt as an `Error` (the logger redacts it once more, harmlessly), the operation and the workspace. */
function logExtra(err: LogError, ctx: ErrorContext): LogExtra {
  const extra: LogExtra = { err: err.stack ? Object.assign(new Error(err.message), { stack: err.stack }) : err.message };

  if (ctx.op) extra.op = ctx.op;

  if (ctx.ws) extra.ws = ctx.ws;

  return extra;
}

const sharedReporter = (): Reporter =>
  (shared ??= createReporter({
    store: engineErrorStore(),
    now: Date.now,
    build: () => engineLog("engine").build,
    later: (fn, ms) => void setTimeout(fn, ms).unref(),
    log: (component, message, err, ctx) => engineLog(component).logger.error(component.includes(".") ? `[${component}] ${message}` : message, logExtra(err, ctx)),
  }));

/**
 * Report an error the engine caught (a `best effort` catch) or crashed on: a leveled log line plus a deduplicated record. `component` is the
 * part of the engine (`server.reclaim`, `sidebar`, `watch`); `ctx` names the workspace and the operation that failed. Never throws.
 */
export function reportError(component: string, err: Thrown, ctx?: ErrorContext): void {
  sharedReporter().report(component, err, ctx);
}

registerErrorSink({ report: reportError, flush: flushErrors });

/** Writes held counts and buffered log lines. Called at exit. */
export function flushErrors(): void {
  shared?.flush();
  flushLogs();
}
