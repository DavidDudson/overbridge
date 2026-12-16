/**
 * What a periodic job costs besides wall time: cpu, child processes spawned and `gh` calls, counted per process. Imports nothing, so
 * `bounded.ts` and `util.ts` can count without a cycle.
 */

/** What one job used between `startMeter` and the function it returned. */
export interface JobUse {
  /** User plus system cpu of this process, in ms. Includes work other jobs did in the same process meanwhile. */
  cpuMs: number;
  /** Children started through `bounded()`. */
  children: number;
  /** `gh` calls started through `run`, `runAsync` and the rate-limit probe. */
  gh: number;
}

const counts = { children: 0, gh: 0 };

/** Count one child process started under a limit (`bounded`). */
export const countChild = (): void => {
  counts.children += 1;
};

/** Count one `gh` call, where it is spawned (`run`, `runAsync`, the rate-limit probe). */
export const countGh = (): void => {
  counts.gh += 1;
};

let failedRuns = 0;

/** Mark the running job failed although it exits 0 (a refresh that kept its cached rows); `timedPass` then records an error. */
export const markJobFailed = (): void => {
  failedRuns += 1;
};

/** Start watching for `markJobFailed`; the result says whether it was called since. */
export const watchFailure = (): (() => boolean) => {
  const seen = failedRuns;

  return () => failedRuns !== seen;
};

/** Count one spawn of `cmd` when it is `gh`. */
export const countGhCmd = (cmd: readonly string[]): void => {
  if (cmd[0] === "gh") countGh();
};

const cpuNowMs = (): number => {
  const u = process.cpuUsage();

  return (u.user + u.system) / 1000;
};

/** Subcommands whose `<sub> refresh` is a periodic job, and the job name each records under. */
const REFRESH_JOBS = new Map([["top", "top-refresh"], ["prs", "prs-refresh"], ["reviews", "reviews-refresh"], ["worklist", "worklist-refresh"], ["silence", "mention-scan"]]);

/** The job name a periodic child command records under (`watch tick`, `top sweep`, `<list> refresh`, `silence refresh`, `decorators run`), or undefined for any other command. */
export function jobOfCommand(sub: string | undefined, rest: readonly string[]): string | undefined {
  if (sub === "watch" && rest[0] === "tick") return "watch-tick";

  if (sub === "decorators" && rest[0] === "run") return "decorators";

  // `top` takes flags before its action (`top --ws demo refresh`), so read the first positional, as its handler does
  const action = sub === "top" ? firstPositional(rest) : rest[0];

  if (sub === "top" && action === "sweep") return "sweep";

  return sub !== undefined && action === "refresh" ? REFRESH_JOBS.get(sub) : undefined;
}

/** The first word of `args` that is not a flag or the value of `--ws`. */
function firstPositional(args: readonly string[]): string | undefined {
  for (let i = 0; i < args.length; i += 1) {
    if (args[i] === "--ws") i += 1;
    else if (!args[i]!.startsWith("-")) return args[i];
  }

  return undefined;
}

/** Start measuring; call the result once the job ends. */
export function startMeter(): () => JobUse {
  const cpu = cpuNowMs();
  const children = counts.children;
  const gh = counts.gh;

  return () => ({ cpuMs: Math.max(0, Math.round(cpuNowMs() - cpu)), children: counts.children - children, gh: counts.gh - gh });
}
