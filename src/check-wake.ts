import { CheckExit } from "./check-queue";
import { eventOf, InboxCategory, type InboxEvent } from "./inbox";
import { WATCH_MARKER } from "./watch-turn";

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

export const LOST_AFTER_MS = 2 * 60_000;

export const WAKE_TAIL_LINES = 40;

export const sameCheck = (a: WakeCheck, b: WakeCheck): boolean => a.repo === b.repo && a.command === b.command && a.stamp === b.stamp && a.passDir === b.passDir;

export const wakeMessage = (command: string): string =>
  `overbridge check: queued behind other checks, so it keeps its place and runs detached once its turn comes. Its result is typed into this session when it ends, together with any other check queued now. End your turn now: do not rerun it, sleep, or read its output while it waits: ${command}`;

export const pendingEntries = (file: WakeFile): WakeEntry[] => file.batches.flatMap((b) => b.entries.filter((e) => !e.result));

export const pendingCount = (file: WakeFile): number => pendingEntries(file).length;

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

export const sweepLost = (file: WakeFile, live: (check: WakeCheck) => boolean, nowMs: number): WakeFile => ({
  batches: file.batches.map((b) => ({
    ...b,
    entries: b.entries.map((e): WakeEntry => {
      if (e.result) {
        return e;
      }

      if (live(e)) {
        return { ...e, missingSinceMs: undefined };
      }

      const since = e.missingSinceMs ?? nowMs;

      return nowMs - since >= LOST_AFTER_MS ? { ...e, missingSinceMs: undefined, result: { exit: CheckExit.GaveUp, outcome: WakeOutcome.Lost, tail: "", endedAtMs: nowMs } } : { ...e, missingSinceMs: since };
    }),
  })),
});

const isReady = (b: WakeBatch): boolean => b.entries.every((e) => e.result !== undefined);

export const readyBatches = (file: WakeFile): WakeBatch[] => file.batches.filter(isReady);

/** Drop what was delivered from `file`: a batch that took another check after the read keeps it, so its result is still sent. */
export const withoutDelivered = (file: WakeFile, delivered: readonly WakeBatch[]): WakeFile => ({
  batches: file.batches.flatMap((b) => {
    const sent = delivered.find((d) => d.id === b.id);
    const left = sent ? b.entries.filter((e) => !sent.entries.some((s) => sameCheck(s, e))) : b.entries;

    return left.length ? [{ ...b, entries: left }] : [];
  }),
});

export const withoutBatches = (file: WakeFile, ids: readonly string[]): WakeFile => ({ batches: file.batches.filter((b) => !ids.includes(b.id)) });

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

const entriesOf = (batches: readonly WakeBatch[]): WakeEntry[] => batches.flatMap((b) => b.entries);

const label = (e: WakeEntry): string => {
  const r = e.result;

  if (!r) {
    return "pending";
  }

  return r.outcome === WakeOutcome.Failed ? `failed (exit ${r.exit})` : r.outcome;
};

export function wakeReport(batches: readonly WakeBatch[]): string {
  return entriesOf(batches)
    .map((e) => {
      const head = `${label(e)}: overbridge check ${e.repo} -- ${e.command}${e.passDir ? ` (in ${e.passDir})` : ""}`;
      const tail = e.result?.tail.trim() ? `\n${e.result.tail.trimEnd()}` : "";

      const why =
        e.result?.outcome === WakeOutcome.NotRun
          ? "\nit never ran: the queue stayed busy past wait-seconds, or files changed before its turn; run it again"
          : e.result?.outcome === WakeOutcome.Lost
            ? "\nits detached run ended without a result; run it again"
            : "";

      return `${head}${why}${tail}`;
    })
    .join("\n\n");
}

export function wakePrompt(batches: readonly WakeBatch[], reportPath: string): string {
  const entries = entriesOf(batches);
  const bad = entries.filter((e) => e.result?.outcome !== WakeOutcome.Passed);
  const passed = entries.length - bad.length;
  const list = bad.slice(0, 5).map((e) => `${label(e)} \`${e.command}\``);
  const more = bad.length > 5 ? ` and ${bad.length - 5} more` : "";
  const head = `${WATCH_MARKER} queued checks finished: ${passed}/${entries.length} passed`;

  const next = bad.length
    ? `. Not passed: ${list.join("; ")}${more}. Read ${reportPath} for their output, fix what failed and rerun only those checks.`
    : `. Every result is in ${reportPath}. Carry on from where you stopped.`;

  return `${head}${next} When a check says it is queued, end your turn again: the result is typed in here.`;
}

const hashOf = (text: string): string => {
  let h = 5381;

  for (const ch of text) {
    h = (Math.imul(h, 33) + ch.codePointAt(0)!) | 0;
  }

  return (h >>> 0).toString(36);
};

/** Stable for the same finished entries, so a retried delivery never adds a second event; a batch that took more checks since gets a new one. */
export const wakeEventId = (batches: readonly WakeBatch[]): string =>
  `check-result:${batches.map((b) => b.id).join("+")}:${hashOf(entriesOf(batches).map((e) => `${e.repo}\0${e.command}\0${e.stamp}\0${e.result?.outcome ?? ""}`).join("\n"))}`;

export function wakeEvent(batches: readonly WakeBatch[], reportPath: string | undefined, nowMs: number): InboxEvent {
  const entries = entriesOf(batches);
  const bad = entries.filter((e) => e.result?.outcome !== WakeOutcome.Passed);
  const head = `queued checks finished: ${entries.length - bad.length}/${entries.length} passed`;
  const list = bad.length ? `. Not passed: ${bad.slice(0, 5).map((e) => `${label(e)} \`${e.command}\``).join("; ")}${bad.length > 5 ? ` and ${bad.length - 5} more` : ""}` : "";

  return eventOf({ id: wakeEventId(batches), category: InboxCategory.CheckResult, atMs: nowMs, summary: `${head}${list}`, body: wakeReport(batches), reportPath });
}

export const WakeStep = { Deliver: "deliver", Thaw: "thaw", Icebox: "icebox", Wait: "wait" } as const;

export type WakeStep = (typeof WakeStep)[keyof typeof WakeStep];

export interface WakeFacts {
  ready: boolean;
  pending: boolean;
  iceboxedForChecks: boolean;
  iceboxedOtherwise: boolean;
  ordinary: boolean;
  focused: boolean;
  agentBusy: boolean;
  restingMs: number | undefined;
  iceboxAfterMinutes: number;
}

export function wakeStep(f: WakeFacts): WakeStep {
  if (f.ready) {
    if (f.iceboxedForChecks) {
      return WakeStep.Thaw;
    }

    return f.iceboxedOtherwise || f.agentBusy ? WakeStep.Wait : WakeStep.Deliver;
  }

  const idle = f.restingMs !== undefined && f.iceboxAfterMinutes > 0 && f.restingMs >= f.iceboxAfterMinutes * 60_000;

  return f.pending && idle && f.ordinary && !f.focused && !f.iceboxedForChecks && !f.iceboxedOtherwise ? WakeStep.Icebox : WakeStep.Wait;
}
