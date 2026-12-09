/**
 * The sort every Stats table starts in, and why. Each is the metric that puts the problem first: time sinks by the time
 * they take, latency by the worst case (p95 or max), failure views by how often it happened. A view shows its sort in the
 * frame title and the header cell (`by worst ▼`), and the sort keys change it from there. Pure: types only.
 *
 * List views (kept in step with the constants in each view's file by `test/stats-defaults.test.ts`):
 * - sessions by workspace: `in turns` (time the agent spent working: the biggest sink is the first row)
 * - sessions by repo: `run time` (check time spent per repo)
 * - commands: `worst` (slowest single run; `s` steps to total, runs, mean)
 * - hooks: `p95` (hook latency tail, since every tool call pays it)
 * - timeouts: `timeout` (checks the queue killed most; a failure count, speed is not the point)
 * - denials, errors: `count` (most frequent first; failures, not speed)
 * - usage: `mem`; procs: `cpu` (the heaviest resource first)
 * - mob review reviewers: `p95` (slowest reviewer); panel runs: `wall` (slowest panel)
 * - recent checks: `run` (longest run); recent calls: `took` (longest call)
 * - check queue: stays in queue order. That is the order the checks will run, and moving a check only works there.
 */
import type { SortState } from "./table-sort";

const desc = (column: string): SortState => ({ column, desc: true });

export const WORKSPACE_DEFAULT = desc("in turns");

export const REPO_DEFAULT = desc("run time");

export const REVIEWERS_DEFAULT = desc("p95");

export const REVIEW_RUNS_DEFAULT = desc("wall");

export const RECENT_CHECKS_DEFAULT = desc("run");

export const RECENT_CALLS_DEFAULT = desc("took");

/** The dashboard's tables by `DashTable.id`: time sinks by time, the rest by their problem column. */
export const DASH_DEFAULTS = new Map(
  Object.entries({
  tools: desc("time"),
  bash: desc("time"),
  checks: desc("time"),
  skills: desc("runs"),
  "skill tokens": desc("tokens"),
  stages: desc("wall"),
  reclaims: desc("asleep"),
  denials: desc("count"),
  prs: desc("open→merge"),
  cycles: desc("total"),
  idle: desc("idle"),
  commands: desc("worst"),
  } satisfies Record<string, SortState>),
);
