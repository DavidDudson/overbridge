import { fileStore, type HistoryStore, type HookImpl, type HookName, type HookOutcome, type HookRecord } from "./history";
import { envVar, metaDir, ORCHESTRATION_ENV } from "./paths";
import { join } from "node:path";

/**
 * How long each overbridge hook process takes, so intermittent hook timeouts can be traced to a stage. A hook run builds a timer
 * at its start, wraps its stages in `run`/`wait`, and writes one `HookRecord` when it ends. The agent hook and the guard import
 * this on every tool call, so it imports `history.ts`, `paths.ts` and node builtins only, and a fault in it never reaches the agent.
 */

/** The hook timing files are small and old ones matter little: a quarter of the history file's size keeps weeks of calls. */
export const HOOK_TIMING_MAX_BYTES = 1024 * 1024;

export const hookTimingDir = () => join(metaDir(), "hook-timing");

/** The store the hook timing records go to. */
export const hookTimingStore = (): HistoryStore => fileStore(hookTimingDir(), HOOK_TIMING_MAX_BYTES);

export interface HookTimer {
  /** Time `fn` as the stage `name`; a promise it returns is timed until it settles. Times add up when a stage runs twice. */
  run<T>(name: string, fn: () => T): T;
  /** Name the event and tool of the payload, once it is read. */
  payload(event: string | undefined, tool: string | undefined): void;
  /** The record for a run that ends now. */
  finish(outcome: HookOutcome): HookRecord;
}

export interface TimerClock {
  /** Milliseconds since the process started. */
  sinceStart(): number;
  /** Epoch ms. */
  now(): number;
}

const realClock: TimerClock = { sinceStart: () => process.uptime() * 1000, now: Date.now };

/** A timer that measures nothing: for a caller that was handed none. */
export const NO_TIMER: HookTimer = {
  run: (_name, fn) => fn(),
  payload: () => undefined,
  finish: () => ({ kind: "hook", at: 0, hook: "hook", event: "", ms: 0, boot: 0, stages: {}, outcome: "ok", impl: "ts" }),
};

const round = (ms: number) => Math.round(ms * 10) / 10;

/** Start timing the hook `hook`. The time before this call (the runtime boot and the imports) is its `boot`. */
export function startHookTimer(hook: HookName, clock: TimerClock = realClock, impl: HookImpl = "ts"): HookTimer {
  const boot = clock.sinceStart();
  const stages: Record<string, number> = {};
  let event = "";
  let tool: string | undefined;

  const add = (name: string, ms: number) => {
    stages[name] = round((stages[name] ?? 0) + ms);
  };

  return {
    run<T>(name: string, fn: () => T): T {
      const from = clock.sinceStart();
      let settled = false;

      try {
        const result = fn();

        if (result instanceof Promise) {
          settled = true;

          // SAFETY: `result` is a Promise<U> and T is Promise<U>: `finally` returns a promise of the same value
          return result.finally(() => add(name, clock.sinceStart() - from)) as T;
        }

        return result;
      } finally {
        if (!settled) add(name, clock.sinceStart() - from);
      }
    },
    payload(e, t) {
      event = e ?? "";
      tool = t;
    },
    finish(outcome) {
      const record: HookRecord = { kind: "hook", at: clock.now(), hook, event, ms: round(clock.sinceStart()), boot: round(boot), stages: { ...stages }, outcome, impl };

      if (tool) record.tool = tool.slice(0, 80);

      return record;
    },
  };
}

/** Whether timing is on: `OVERBRIDGE_NO_HOOK_TIMING` turns it off. */
export const hookTimingOn = (env: Record<string, string | undefined> = process.env) => !env.OVERBRIDGE_NO_HOOK_TIMING;

/** Write the record for a finished run to `ws`'s hook timing file. Best effort: a hook never fails for its timing. */
export function recordHookTiming(ws: string | undefined, record: HookRecord, store: () => HistoryStore = hookTimingStore) {
  try {
    if (!ws || !hookTimingOn()) return;
    store().append(ws, record);
  } catch {
    // measuring must not cost the agent a call
  }
}

/** The workspace (or orchestration tab) a hook process belongs to, from its environment. */
export const hookWorkspace = () => envVar("NAME") || process.env[ORCHESTRATION_ENV] || undefined;
