import type { ReviewerView } from "./reviewers";

/**
 * `overbridge pr checks`: a PR's checks as `gh pr checks --json name,state,bucket,link` prints them, read from the server's
 * shared PR batch instead of GitHub. An agent waiting on CI polls this, so ten agents polling cost one batched read per
 * repo per TTL, not one GraphQL call each per poll.
 */

/** `gh pr checks`'s buckets. */
export const CheckBucket = { Pass: "pass", Fail: "fail", Pending: "pending", Skipping: "skipping", Cancel: "cancel" } as const;

export type CheckBucket = (typeof CheckBucket)[keyof typeof CheckBucket];

export interface CheckRow {
  name: string;
  state: string;
  bucket: CheckBucket;
  link: string;
}

const FAIL_STATES: ReadonlySet<string> = new Set(["FAILURE", "ERROR", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"]);
const SKIP_STATES: ReadonlySet<string> = new Set(["SKIPPED", "NEUTRAL"]);

/** A check's state in `gh pr checks`'s bucket: anything not finished is pending. */
export function bucketOf(state: string): CheckBucket {
  if (state === "SUCCESS") return CheckBucket.Pass;

  if (SKIP_STATES.has(state)) return CheckBucket.Skipping;

  if (FAIL_STATES.has(state)) return CheckBucket.Fail;

  return state === "CANCELLED" ? CheckBucket.Cancel : CheckBucket.Pending;
}

type Context = NonNullable<ReviewerView["statusCheckRollup"]>[number];

/** One rollup context as a row: a check run's conclusion once it has one, else its status; a commit status's state. */
export const rowOf = (c: Context): CheckRow => {
  const state = c.status === undefined ? (c.state ?? "PENDING") : c.status === "COMPLETED" ? (c.conclusion ?? "COMPLETED") : c.status;

  return { name: c.name ?? c.context ?? "", state, bucket: bucketOf(state), link: c.detailsUrl ?? c.targetUrl ?? "" };
};

// A queued run has no startedAt yet, yet it is newer than every run that has one
const startOf = (c: Context): string => c.startedAt ?? (c.status !== undefined && c.status !== "COMPLETED" ? "~" : "");

/** One row per check name, the newest run kept, as `gh pr checks` does: a re-run leaves the failed run in the rollup too. */
export const newestPerName = (contexts: readonly Context[]): Context[] =>
  [
    ...contexts
      .reduce((byName, c) => {
        const name = c.name ?? c.context ?? "";
        const kept = byName.get(name);

        return kept && startOf(kept) > startOf(c) ? byName : new Map(byName).set(name, c);
      }, new Map<string, Context>())
      .values(),
  ];
