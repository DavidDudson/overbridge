import type { EventEmitter } from "node:events";
import { appendFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { metaDir } from "./paths";
import { createPainter, type PainterOptions } from "./painter";
import { recordRender } from "./render-stats";
import { LEAVE_SCREEN } from "./term";

/**
 * What every pane process shares to stay up: one painter over stdout that never throws, a stdout `error` handler (a dead
 * terminal raises EPIPE or EIO there, which would otherwise end the process as an uncaught error), and a guard on stray
 * errors: an uncaught exception is logged and ends the pane (so the cause is on record and the pane is reopened, not left
 * frozen), a rejected promise is logged and survived unless they flood, so a bug cannot spin a pane at full speed.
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
  logFile?: string;
  /** Where `uncaughtException` and `unhandledRejection` arrive; the process. */
  proc?: EventEmitter;
  /** Where the terminal's write errors arrive; stdout. */
  out?: EventEmitter;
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

/** Put the terminal back (leave the alternate screen, cooked input) before the process goes; a gone terminal makes both fail quietly. */
function restoreTerminal() {
  try {
    process.stdout.write(LEAVE_SCREEN);
    process.stdin.setRawMode?.(false);
  } catch {
    // nothing to restore on a terminal that is gone
  }
}

/**
 * Install the pane's error guards once. A gone terminal exits quietly (tmux closed the pane); an uncaught exception is
 * logged to `<meta>/logs/panes.log` and ends the pane with the screen restored, so the cause is on record and whatever
 * reopens panes can start a fresh one rather than leave a frozen frame; a rejected promise is logged and survived, unless
 * they flood.
 */
export function guardPane(name: string, deps: PaneGuardDeps = {}): void {
  const logFile = deps.logFile ?? join(metaDir(), "logs", "panes.log");

  if (guarded && !deps.proc) return;
  guarded = true;
  const now = deps.now ?? Date.now;

  const exit =
    deps.exit ??
    ((code: number) => {
      restoreTerminal();
      process.exit(code);
    });

  const proc: EventEmitter = deps.proc ?? process;
  const out: EventEmitter = deps.out ?? process.stdout;
  const counter = createFaultCounter();

  const log =
    deps.log ??
    ((line: string) => {
      try {
        mkdirSync(dirname(logFile), { recursive: true });
        appendFileSync(logFile, `${new Date(now()).toISOString()} ${name} ${line}\n`);
      } catch {
        // the log is best effort
      }
    });

  const survive = (e: PaneFault) => {
    if (isTerminalGone(e)) return exit(0);
    log(message(e));

    if (counter.record(now())) {
      log("too many errors, exiting");
      exit(1);
    }
  };

  out.on("error", survive);

  proc.on("uncaughtException", (e: PaneFault) => {
    if (isTerminalGone(e)) return exit(0);
    log(`uncaught: ${message(e)}`);
    exit(1);
  });

  proc.on("unhandledRejection", (reason: PaneFault) => survive(reason instanceof Error ? reason : String(reason)));
}

/** The painter a pane draws through: stdout, no throw out of `paint`, frames recorded when render stats are on. */
export function createPanePainter(opts: PainterOptions = {}) {
  const sync = process.env.OVERBRIDGE_NO_SYNC_OUTPUT ? false : (opts.sync ?? true);
  const rowDiff = process.env.OVERBRIDGE_NO_ROW_DIFF ? false : (opts.rowDiff ?? true);

  return createPainter((text) => void process.stdout.write(text), {
    ...opts,
    sync,
    rowDiff,
    onFrame: (f) => {
      recordRender({ kind: "frame", ...f });
      opts.onFrame?.(f);
    },
  });
}
