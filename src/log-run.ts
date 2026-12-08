import { appendFile } from "node:fs/promises";
import { appendFileSync, mkdirSync, readdirSync, statSync, unlinkSync } from "node:fs";
import { join } from "node:path";
import { defaultLogConfig, componentOfFile, createLogger, isLogLevel, type LogConfig, type LogFile, type LogFs, type Logger, type LoggerDeps, type Thrown } from "./log";
import { envVar, metaDir } from "./paths";
import { overbridgeBuildTime, overbridgeVersion } from "./version";

// The real side of `src/log.ts`: files under `<meta>/logs` (0600), one logger per component per process, the root `logs` config.
// Not imported by the agent hook.

export const logsDir = () => join(metaDir(), "logs");

export const realLogFs: LogFs = {
  mkdir: (dir) => void mkdirSync(dir, { recursive: true, mode: 0o700 }),
  append: (path, data) => appendFile(path, data, { mode: 0o600 }),
  appendSync: (path, data) => appendFileSync(path, data, { mode: 0o600 }),
  size(path) {
    try {
      return statSync(path).size;
    } catch {
      return 0;
    }
  },
  list(dir) {
    try {
      return readdirSync(dir).flatMap((name): LogFile[] => {
        const component = componentOfFile(name);

        if (!component) return [];
        const path = join(dir, name);
        const st = statSync(path);

        return [{ path, component, bytes: st.size, mtimeMs: st.mtimeMs }];
      });
    } catch {
      return [];
    }
  },
  remove(path) {
    try {
      unlinkSync(path);
    } catch {
      // already gone
    }
  },
};

let config: LogConfig = defaultLogConfig();

/** The log settings in force; `OVERBRIDGE_LOG_LEVEL` wins over the config's level. */
export const logConfig = (): LogConfig => {
  const level = process.env.OVERBRIDGE_LOG_LEVEL;

  return isLogLevel(level) ? { ...config, level } : config;
};

/** Applies the root `logs` block (`RootLayers.logs`). */
export const setLogConfig = (next: LogConfig): void => {
  config = next;
};

const SESSION = `${Date.now().toString(36)}${process.pid.toString(36)}`;

/** The session id every log line of this process carries. */
export const logSession = () => envVar("SESSION") ? `${envVar("SESSION")}-${SESSION}` : SESSION;

const buildId = (): string => {
  const t = overbridgeBuildTime();

  return t === undefined ? overbridgeVersion() : `${overbridgeVersion()}@${t}`;
};

const PRUNE_EVERY_MS = 10 * 60 * 1000;

/** One logger per file component: `server.reclaim` writes through the `server` logger, since both name the same file. */
export interface EngineLog {
  logger: Logger;
  build: string;
}

const loggers = new Map<string, EngineLog>();

/** What `src/engine-error.ts` registers when it loads, so the exit and crash handlers need no async import. */
export interface ErrorSink {
  report: (component: string, err: Thrown, ctx: { what: string; fatal?: boolean }) => void;
  flush: () => void;
}

let errorSink: ErrorSink | undefined;

export const registerErrorSink = (sink: ErrorSink): void => {
  errorSink = sink;
};

/** The logger of `component` in this process, made on first use. */
export function engineLog(component: string): EngineLog {
  const base = component.split(".")[0] ?? component;
  const have = loggers.get(base);

  if (have) return have;
  const build = buildId();

  const deps: LoggerDeps = {
    fs: realLogFs,
    now: Date.now,
    later: (fn, ms) => void setTimeout(fn, ms).unref(),
    dir: logsDir(),
    config: logConfig,
    component: base,
    pid: process.pid,
    session: logSession(),
    build,
  };

  const ws = envVar("NAME");

  if (ws) deps.ws = ws;
  const logger = createLogger(deps);
  const made: EngineLog = { logger, build };

  loggers.set(base, made);

  return made;
}

/** Writes every buffered line now. */
export function flushLogs(): void {
  for (const { logger } of loggers.values()) logger.flush();
}

const CRASH_GRACE_MS = 2000;

/**
 * An uncaught exception or rejected promise: report it, then exit 1 as the runtime would without a handler, and print the trace to stderr
 * as it would. The process never survives a crash, even when reporting fails (an upgrade can delete the module under a running server).
 */
function crash(component: string, err: Thrown, what: string): void {
  const die = () => {
    flushLogs();
    process.exit(1);
  };

  process.stderr.write(`${err instanceof Error ? (err.stack ?? err.message) : String(err)}\n`);
  setTimeout(die, CRASH_GRACE_MS).unref();

  try {
    const sink = errorSink;

    if (sink) {
      sink.report(component, err, { what, fatal: true });
      sink.flush();
      die();

      return;
    }

    void import("./engine-error")
      .then((m) => {
        m.reportError(component, err, { what, fatal: true });
        m.flushErrors();
      })
      .catch(() => undefined)
      .finally(die);
  } catch {
    die();
  }
}

let started = false;

/**
 * Starts logging for a long-lived process: loads the root `logs` block, prunes old files now and every ten minutes, flushes at exit
 * and reports a crash or a rejected promise. Idempotent. Never throws.
 */
export function startLogging(component: string): Logger {
  const { logger } = engineLog(component);

  if (started) return logger;
  started = true;

  try {
    void import("./project-config")
      .then(({ loadRootLayers }) => setLogConfig(loadRootLayers().logs))
      .catch((e) => logger.warn(`logs config not loaded, using defaults: ${e instanceof Error ? e.message : String(e)}`))
      .finally(() => logger.prune());
    setInterval(() => {
      for (const l of loggers.values()) l.logger.prune();
    }, PRUNE_EVERY_MS).unref();
    process.on("exit", () => {
      errorSink?.flush();
      flushLogs();
    });
    process.on("uncaughtException", (e) => crash(component, e, "uncaught exception"));
    process.on("unhandledRejection", (e) => crash(component, e, "unhandled rejection"));
  } catch {
    // logging is optional
  }

  return logger;
}
