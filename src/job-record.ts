import { TIMED_OUT_CODE } from "./bounded";
import { startMeter, watchFailure, type JobUse } from "./job-meter";
import { fileStore, type HistoryStore, type JobOutcome, type JobRecord } from "./history";
import { metaDir } from "./paths";
import { join } from "node:path";

/**
 * Per-job run records for the server's periodic passes: how long each took, how it ended and how often a tick was skipped because
 * the last pass was still running. They go to their own store, `<meta>/job-history/server.jsonl`, so they never shorten the Claude history.
 * Imports `history.ts`, `bounded.ts`, `paths.ts` and node builtins only.
 */

/** Job records are small and old ones matter little. */
export const JOB_HISTORY_MAX_BYTES = 1024 * 1024;

/** The one history file the server's jobs share. */
export const JOB_WS = "server";

export const jobHistoryStore = (): HistoryStore => fileStore(join(metaDir(), "job-history"), JOB_HISTORY_MAX_BYTES);

/** Record one finished run of `job` that took `ms` and ended `ok` or `error`, from a process that timed it itself. */
export function recordRun(job: string, ms: number, ok: boolean, deps: JobDeps = realJobDeps(), use?: JobUse): void {
  put(deps, { kind: "job", at: deps.now(), job, ms, outcome: ok ? "ok" : "error", ...use });
}

export const outcomeOf = (code: number): JobOutcome => (code === 0 ? "ok" : code === TIMED_OUT_CODE ? "timeout" : "error");

export interface JobDeps {
  now: () => number;
  append: (record: JobRecord) => void;
}

export const realJobDeps = (): JobDeps => ({
  now: Date.now,
  append: (record) => jobHistoryStore().append(JOB_WS, record),
});

/** Append, best effort: measuring a pass never breaks it. */
function put(deps: JobDeps, record: JobRecord) {
  try {
    deps.append(record);
  } catch {
    // a full disk or a bad meta dir must not stop the pass
  }
}

/** Run `run` and record its time, cost (cpu, children, gh calls: the whole process, so concurrent jobs count too) and outcome under `job`; a throw is recorded as an error and rethrown. */
export async function timedPass(job: string, run: () => Promise<number>, deps: JobDeps = realJobDeps()): Promise<number> {
  const start = deps.now();
  const stop = startMeter();
  const flagged = watchFailure();

  try {
    const code = await run();
    const outcome = code === 0 && flagged() ? "error" : outcomeOf(code);

    put(deps, { kind: "job", at: deps.now(), job, ms: deps.now() - start, outcome, exit: code, ...stop() });

    return code;
  } catch (e) {
    put(deps, { kind: "job", at: deps.now(), job, ms: deps.now() - start, outcome: "error", ...stop() });

    throw e;
  }
}

/** Record a tick that was skipped because the last run of `job` was still running. */
export function skippedPass(job: string, deps: JobDeps = realJobDeps()): void {
  put(deps, { kind: "job", at: deps.now(), job, ms: 0, outcome: "skipped" });
}
