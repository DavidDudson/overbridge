import { appendFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { metaDir } from "./paths";
import { createPainter, type PainterOptions } from "./painter";
import { recordRender } from "./render-stats";

/**
 * What every pane process shares to stay up: one painter over stdout that never throws, a stdout `error` handler (a dead
 * terminal raises EPIPE or EIO there, which would otherwise end the process as an uncaught error), and a guard on stray
 * errors that logs them and gives up only when they come in a flood, so a bug cannot spin a pane at full speed.
 */

/** What a stray error reaches the guard as: an Error, or the text of a non-Error rejection. */
export type PaneFault = Error | string;

/** Errors that mean the terminal is gone: the pane has nothing left to draw on. */
const GONE = new Set(["EPIPE", "EIO", "ENXIO", "EBADF", "ERR_STREAM_DESTROYED"]);

export const isTerminalGone = (e: PaneFault): boolean => e instanceof Error && "code" in e && GONE.has(String(e.code));

/** A pane that logs this many stray errors inside `FAULT_WINDOW_MS` exits instead of spinning. */
export const FAULT_CAP = 20;
export const FAULT_WINDOW_MS = 10_000;

export interface PaneGuardDeps {
  now?: () => number;
  exit?: (code: number) => void;
  log?: (line: string) => void;
}

/** Counts faults in a sliding window; `true` from `record` means the flood cap was hit. */
export function createFaultCounter(cap = FAULT_CAP, windowMs = FAULT_WINDOW_MS) {
  let times: number[] = [];

  return {
    record(nowMs: number): boolean {
      times = [...times.filter((t) => nowMs - t < windowMs), nowMs];

      return times.length >= cap;
    },
  };
}

let guarded = false;

const message = (e: PaneFault) => (e instanceof Error ? e.message : e);

/**
 * Install the pane's error guards once. A gone terminal exits quietly (tmux closed the pane); any other uncaught error or
 * rejection is logged to `<meta>/logs/panes.log` and survived, unless they flood.
 */
export function guardPane(name: string, deps: PaneGuardDeps & { logFile?: string } = {}): void {
  const logFile = deps.logFile ?? join(metaDir(), "logs", "panes.log");

  if (guarded && !deps.exit) return;
  guarded = true;
  const now = deps.now ?? Date.now;
  const exit = deps.exit ?? ((code: number) => process.exit(code));
  const counter = createFaultCounter();

  const log =
    deps.log ??
    ((line: string) => {
      if (!logFile) return;

      try {
        mkdirSync(dirname(logFile), { recursive: true });
        appendFileSync(logFile, `${new Date(now()).toISOString()} ${name} ${line}\n`);
      } catch {
        // the log is best effort
      }
    });

  const fault = (e: PaneFault) => {
    if (isTerminalGone(e)) return exit(0);
    log(message(e));

    if (counter.record(now())) {
      log("too many errors, exiting");
      exit(1);
    }
  };

  process.stdout.on("error", fault);
  process.on("uncaughtException", fault);
  process.on("unhandledRejection", (reason) => fault(reason instanceof Error ? reason : String(reason)));
}

/** The painter a pane draws through: stdout, no throw out of `paint`, frames recorded when render stats are on. */
export function createPanePainter(opts: PainterOptions = {}) {
  const sync = process.env.OVERBRIDGE_NO_SYNC_OUTPUT ? false : (opts.sync ?? true);

  return createPainter((text) => void process.stdout.write(text), {
    ...opts,
    sync,
    onFrame: (f) => {
      recordRender({ kind: "frame", ...f });
      opts.onFrame?.(f);
    },
  });
}
