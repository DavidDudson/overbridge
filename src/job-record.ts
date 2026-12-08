import { TIMED_OUT_CODE } from "./bounded";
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

/** Run `run` and record its time and outcome under `job`; a throw is recorded as an error and rethrown. */
export async function timedPass(job: string, run: () => Promise<number>, deps: JobDeps = realJobDeps()): Promise<number> {
  const start = deps.now();

  try {
    const code = await run();

    put(deps, { kind: "job", at: deps.now(), job, ms: deps.now() - start, outcome: outcomeOf(code), exit: code });

    return code;
  } catch (e) {
    put(deps, { kind: "job", at: deps.now(), job, ms: deps.now() - start, outcome: "error" });

    throw e;
  }
}

/** One pass at a time: a tick that finds the last pass of `job` still running is recorded as skipped and returns undefined, else the pass runs timed and its exit code is returned. */
export function singleFlight(job: string, start: () => Promise<number>, deps: JobDeps = realJobDeps()): () => Promise<number | undefined> {
  let running = false;

  return async () => {
    if (running) {
      skippedPass(job, deps);

      return undefined;
    }

    running = true;

    try {
      return await timedPass(job, start, deps);
    } finally {
      running = false;
    }
  };
}

/** Record a tick that was skipped because the last pass of `job` was still running. */
export function skippedPass(job: string, deps: JobDeps = realJobDeps()): void {
  put(deps, { kind: "job", at: deps.now(), job, ms: 0, outcome: "skipped" });
}
