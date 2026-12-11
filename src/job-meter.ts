/**
 * What a periodic job costs besides wall time: cpu, child processes spawned and `gh` calls, counted per process. Imports nothing, so
 * `bounded.ts` and `timeouts.ts` can count without a cycle. The counters are plain integers: measuring costs one addition per call.
 */

/** What one job used between `startMeter` and the function it returned. */
export interface JobUse {
  /** User plus system cpu of this process, in ms. Includes work other jobs did in the same process meanwhile. */
  cpuMs: number;
  /** Children started through `bounded()`. */
  children: number;
  /** `gh` calls started, counted where their time limit is read. */
  gh: number;
}

const counts = { children: 0, gh: 0 };

/** Count one child process started under a limit (`bounded`). */
export const countChild = (): void => {
  counts.children += 1;
};

/** Count one `gh` call (`timeoutMs("gh")`, read once per call). */
export const countGh = (): void => {
  counts.gh += 1;
};

const cpuNowMs = (): number => {
  const u = process.cpuUsage();

  return (u.user + u.system) / 1000;
};

/** Subcommands whose `<sub> refresh` is a periodic job, and the job name each records under. */
const REFRESH_JOBS = new Map([["top", "top-refresh"], ["prs", "prs-refresh"], ["reviews", "reviews-refresh"], ["worklist", "worklist-refresh"], ["silence", "mention-scan"]]);

/** The job name a periodic child command records under (`watch tick`, `top sweep`, `<list> refresh`, `silence refresh`), or undefined for any other command. */
export function jobOfCommand(sub: string | undefined, rest: readonly string[]): string | undefined {
  if (sub === "watch" && rest[0] === "tick") return "watch-tick";

  if (sub === "top" && rest[0] === "sweep") return "sweep";

  return sub !== undefined && rest[0] === "refresh" ? REFRESH_JOBS.get(sub) : undefined;
}

/** Start measuring; call the result once the job ends. */
export function startMeter(): () => JobUse {
  const cpu = cpuNowMs();
  const children = counts.children;
  const gh = counts.gh;

  return () => ({ cpuMs: Math.max(0, Math.round(cpuNowMs() - cpu)), children: counts.children - children, gh: counts.gh - gh });
}
