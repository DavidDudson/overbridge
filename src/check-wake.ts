import { CheckExit } from "./check-queue";

export const WakeOutcome = {
  Passed: "passed",
  Failed: "failed",
  TimedOut: "timed out",
  Stalled: "stalled",
  NotRun: "not run",
  Lost: "lost",
} as const;

export type WakeOutcome = (typeof WakeOutcome)[keyof typeof WakeOutcome];

export interface WakeCheck {
  repo: string;
  command: string;
  stamp: string;
  passDir: string;
}

export interface WakeResult {
  exit: number;
  outcome: WakeOutcome;
  tail: string;
  endedAtMs: number;
}

export interface WakeEntry extends WakeCheck {
  result?: WakeResult | undefined;
  missingSinceMs?: number | undefined;
}

export interface WakeBatch {
  id: string;
  createdAtMs: number;
  entries: WakeEntry[];
}

export interface WakeFile {
  batches: WakeBatch[];
}

export const EMPTY_WAKE: WakeFile = { batches: [] };

export const WAKE_TAIL_LINES = 40;

export const sameCheck = (a: WakeCheck, b: WakeCheck): boolean => a.repo === b.repo && a.command === b.command && a.stamp === b.stamp && a.passDir === b.passDir;

export const wakeMessage = (command: string): string =>
  `overbridge check: queued behind other checks, so it keeps its place and runs detached once its turn comes. Its result is typed into this session when it ends, together with any other check queued now. End your turn now: do not rerun it, sleep, or read its output while it waits: ${command}`;

export function addWake(file: WakeFile, id: string, check: WakeCheck, nowMs: number): WakeFile {
  const batch = file.batches.find((b) => b.id === id);

  if (batch?.entries.some((e) => !e.result && sameCheck(e, check))) {
    return file;
  }

  const entry: WakeEntry = { repo: check.repo, command: check.command, stamp: check.stamp, passDir: check.passDir };

  return {
    batches: batch ? file.batches.map((b) => (b.id === id ? { ...b, entries: [...b.entries, entry] } : b)) : [...file.batches, { id, createdAtMs: nowMs, entries: [entry] }],
  };
}

/** An entry takes a result while it has none, and a real one replaces `lost`: the sweep only guessed that the run was gone. */
export const awaitsResult = (e: WakeEntry): boolean => !e.result || e.result.outcome === WakeOutcome.Lost;

export const settleWake = (file: WakeFile, check: WakeCheck, result: WakeResult): WakeFile => ({
  batches: file.batches.map((b) => ({ ...b, entries: b.entries.map((e) => (awaitsResult(e) && sameCheck(e, check) ? { ...e, result, missingSinceMs: undefined } : e)) })),
});

export function wakeOutcomeOf(exit: number): WakeOutcome {
  switch (exit) {
    case 0:
      return WakeOutcome.Passed;
    case CheckExit.GaveUp:
      return WakeOutcome.NotRun;
    case CheckExit.TimedOut:
      return WakeOutcome.TimedOut;
    case CheckExit.Stalled:
      return WakeOutcome.Stalled;
    default:
      return WakeOutcome.Failed;
  }
}
