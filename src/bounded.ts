/** Shared run-with-timeout helper: TERM then KILL on a child's process group (limits: `src/timeouts.ts`). Imports `job-meter.ts` only. */
import { countChild } from "./job-meter";

/** What a limit bounds: a short periodic pass, a long job (watch tick, sweep, reclaim, mention scan), a pane refresh child, a `gh` call, a `git` call, a quick local query. */
export type TimeoutKind = "pass" | "job" | "refresh" | "gh" | "git" | "query";

export type TimeoutSeconds = Record<TimeoutKind, number>;

export const TIMEOUT_KINDS: readonly TimeoutKind[] = ["pass", "job", "refresh", "gh", "git", "query"];

export const DEFAULT_TIMEOUT_SECONDS: TimeoutSeconds = { pass: 120, job: 600, refresh: 180, gh: 60, git: 30, query: 15 };

/** The longest a local helper call (`renice`, `taskpolicy`) may take. */
export const LOCAL_CALL_TIMEOUT_MS = 5_000;

/** The exit code of a child that was killed on its limit, as `timeout(1)` reports it. */
export const TIMED_OUT_CODE = 124;

/** Time between the TERM and the KILL sent to a child that outlived its limit. */
export const KILL_GRACE_MS = 5_000;

export const LATE_FIRE_SLACK_MS = 30_000;

/** The clock and the signal, injectable. */
export interface BoundDeps {
  /** Run `fn` after `ms`; the returned function cancels it. */
  after: (fn: () => void, ms: number) => () => void;
  now: () => number;
  /** Signal a child's whole process group (it leads one when spawned `detached`), else the child alone. */
  signal: (pid: number, signal: "SIGTERM" | "SIGKILL") => void;
}

export const realBoundDeps: BoundDeps = {
  after(fn, ms) {
    const t = setTimeout(fn, ms);
    // a limit never keeps a process alive on its own
    t.unref?.();

    return () => clearTimeout(t);
  },
  now: () => Date.now(),
  signal(pid, signal) {
    for (const target of [-pid, pid]) {
      try {
        process.kill(target, signal);

        return;
      } catch {
        // no such group (the child does not lead one): try the child alone; no such child: it is gone
      }
    }
  },
};

export interface Deadline {
  cancel: () => void;
  suspendedMs: () => number;
}

export const DEADLINE_TICK_MS = 5_000;

export function deadline(fn: () => void, ms: number, deps: Pick<BoundDeps, "after" | "now"> = realBoundDeps): Deadline {
  let awakeMs = 0;
  let suspendedMs = 0;
  let cancel = () => {};

  const arm = (lastMs: number) => {
    const tickMs = Math.min(DEADLINE_TICK_MS, ms - awakeMs);

    cancel = deps.after(() => {
      const nowMs = deps.now();
      const elapsedMs = nowMs - lastMs;
      const asleep = elapsedMs > tickMs + LATE_FIRE_SLACK_MS;

      awakeMs += asleep ? 0 : elapsedMs;
      suspendedMs += asleep ? elapsedMs : 0;

      if (awakeMs >= ms) {
        fn();

        return;
      }

      arm(nowMs);
    }, tickMs);
  };

  arm(deps.now());

  return { cancel: () => cancel(), suspendedMs: () => suspendedMs };
}

/** A running limit: `fired()` says whether the child was killed on it; `cancel()` ends it when the child exits first. */
export interface Watchdog {
  fired: () => boolean;
  cancel: () => void;
}

/** Kill `child` (TERM, then KILL after `KILL_GRACE_MS`) if `cancel` has not been called within `ms`. */
export function watchdog(child: { pid: number }, ms: number, deps: BoundDeps = realBoundDeps): Watchdog {
  let fired = false;
  let cancelKill: (() => void) | undefined;

  const term = deadline(
    () => {
      fired = true;
      deps.signal(child.pid, "SIGTERM");
      cancelKill = deps.after(() => deps.signal(child.pid, "SIGKILL"), KILL_GRACE_MS);
    },
    ms,
    deps,
  );

  return {
    fired: () => fired,
    cancel() {
      term.cancel();
      cancelKill?.();
    },
  };
}

/** The exit code of `child`, or `TIMED_OUT_CODE` once it has been killed on its limit. */
export async function bounded(child: { pid: number; exited: Promise<number> }, ms: number, deps: BoundDeps = realBoundDeps): Promise<number> {
  countChild();

  const dog = watchdog(child, ms, deps);

  try {
    const code = await child.exited;

    return dog.fired() ? TIMED_OUT_CODE : code;
  } finally {
    dog.cancel();
  }
}
