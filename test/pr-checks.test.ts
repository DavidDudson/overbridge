import { describe, expect, test } from "bun:test";
import { bucketOf, CheckBucket, checksReport, parseServedView } from "../src/pr-checks";
import type { PrView } from "../src/top";

const HEAD = "a".repeat(40);
const OLD = "b".repeat(40);
const PR_URL = "https://github.com/o/r/pull/7";

const view = (over: Partial<PrView> = {}): PrView => ({
  url: PR_URL,
  state: "OPEN",
  headRefOid: HEAD,
  statusCheckRollup: [
    { name: "build", status: "COMPLETED", conclusion: "SUCCESS", detailsUrl: "https://ci/build" },
    { name: "test", status: "IN_PROGRESS", detailsUrl: "https://ci/test" },
    { context: "policy-bot", state: "PENDING", targetUrl: "https://policy" },
  ],
  ...over,
});

describe("buckets", () => {
  test.each([
    ["SUCCESS", CheckBucket.Pass],
    ["SKIPPED", CheckBucket.Skipping],
    ["NEUTRAL", CheckBucket.Skipping],
    ["FAILURE", CheckBucket.Fail],
    ["TIMED_OUT", CheckBucket.Fail],
    ["STARTUP_FAILURE", CheckBucket.Fail],
    ["CANCELLED", CheckBucket.Cancel],
    ["IN_PROGRESS", CheckBucket.Pending],
    ["EXPECTED", CheckBucket.Pending],
  ])("%s is %s", (state, bucket) => {
    expect(bucketOf(state)).toBe(bucket);
  });
});

describe("checksReport", () => {
  test("a re-run check shows only its newest run", () => {
    const rerun = view({ statusCheckRollup: [
      { name: "build", status: "COMPLETED", conclusion: "FAILURE", startedAt: "2026-01-01T00:00:00Z" },
      { name: "build", status: "COMPLETED", conclusion: "SUCCESS", startedAt: "2026-01-01T01:00:00Z" },
      { name: "build", status: "COMPLETED", conclusion: "FAILURE", startedAt: "2026-01-01T00:30:00Z" },
    ] });

    expect(checksReport(rerun, HEAD).rows.map((r) => r.state)).toEqual(["SUCCESS"]);
  });

  test.each([["queued last"], ["queued first"]])("a queued re-run beats an older finished run, %s", (order) => {
    const done = { name: "build", status: "COMPLETED", conclusion: "SUCCESS", startedAt: "2026-01-01T00:00:00Z" };
    const queued = { name: "build", status: "QUEUED" };
    const rollup = order === "queued last" ? [done, queued] : [queued, done];

    expect(checksReport(view({ statusCheckRollup: rollup }), HEAD).rows.map((r) => r.bucket)).toEqual([CheckBucket.Pending]);
  });

  test("rows read like gh pr checks: a run's conclusion once done, else its status; a status's state", () => {
    expect(checksReport(view(), HEAD)).toEqual({
      rows: [
        { name: "build", state: "SUCCESS", bucket: CheckBucket.Pass, link: "https://ci/build" },
        { name: "test", state: "IN_PROGRESS", bucket: CheckBucket.Pending, link: "https://ci/test" },
        { name: "policy-bot", state: "PENDING", bucket: CheckBucket.Pending, link: "https://policy" },
      ],
      notes: [],
    });
  });

  test("an old head adds a pending row, so a poll after a push waits for the new commit", () => {
    const { rows, notes } = checksReport(view({ headRefOid: OLD, statusCheckRollup: [] }), HEAD);
    expect(rows).toEqual([{ name: expect.stringContaining("bbbbbbb is not local HEAD aaaaaaa"), state: "PENDING", bucket: CheckBucket.Pending, link: PR_URL }]);
    expect(notes).toHaveLength(1);
    expect(checksReport(view({ headRefOid: OLD }), undefined).notes).toEqual([]);
  });
});

describe("parseServedView", () => {
  test("a reply that is not an object is not a view", () => {
    expect(parseServedView("[]")).toBeUndefined();
    expect(parseServedView(JSON.stringify({ view: 3 }))).toEqual({});
  });
});
