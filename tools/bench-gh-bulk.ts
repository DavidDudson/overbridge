/**
 * Warm-read latency of the TypeScript `GhBulk`, the "before" figure for the Rust port (`crates/ob-gh/tests/perf.rs`).
 * Run: `bun tools/bench-gh-bulk.ts`. Same shape: 40 items held, then 5 of them read 3000 times.
 */
import { GhBulk, type GhRun, Need } from "../src/gh-bulk";
import { runGhRequest } from "../src/gh-bulk-api";
import type { JsonObject } from "../src/json";

const SHA = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

const node = (n: number): JsonObject =>
  n <= 20
    ? { __typename: "Issue", number: n, title: "issue " + n, state: "OPEN", url: "https://x/" + n, labels: { nodes: [{ name: "bug" }] }, closedByPullRequestsReferences: { nodes: [] } }
    : { __typename: "PullRequest", number: n, title: "pr " + n, state: "OPEN", url: "https://x/p" + n, isDraft: false, headRefName: "b" + n, baseRefName: "main", headRefOid: SHA, mergeable: "MERGEABLE", mergeStateStatus: "CLEAN", labels: { nodes: [] }, closingIssuesReferences: { nodes: [] }, reviewThreads: { nodes: [] }, commits: { nodes: [{ commit: { statusCheckRollup: { state: "SUCCESS" } } }] } };

let calls = 0;

const run: GhRun = async (args) => {
  calls++;
  const query = args.find((a) => a.startsWith("query=")) ?? "";
  const repo: JsonObject = {};

  for (const m of query.matchAll(/i(\d+):issueOrPullRequest/g)) repo["i" + m[1]] = node(Number(m[1]));

  return { stdout: JSON.stringify({ data: { rateLimit: { cost: 1, remaining: 4000, resetAt: "2099-01-01T00:00:00Z" }, repository: repo } }), stderr: "", code: 0 };
};


const bulk = new GhBulk({ run, sleep: async () => undefined });

await bulk.read("o/r", Array.from({ length: 40 }, (_, i) => i + 1), { need: Need.Meta });

const five = [3, 12, 24, 31, 40];
const store: number[] = [];
const handler: number[] = [];

for (let i = 0; i < 3000; i++) {
  let t = process.hrtime.bigint();
  await bulk.read("o/r", five, { need: Need.Meta });
  store.push(Number(process.hrtime.bigint() - t));
  t = process.hrtime.bigint();
  const body = JSON.stringify({ op: "items", repo: "o/r", numbers: five, need: "meta" });
  JSON.stringify(await runGhRequest(bulk, JSON.parse(body)));
  handler.push(Number(process.hrtime.bigint() - t));
}


const pct = (xs: number[], p: number) => Math.round((xs.slice().sort((a, b) => a - b)[Math.floor(((xs.length - 1) * p) / 100)] ?? 0) / 1000);

console.log("warm store read of 5 items:        p50 " + pct(store, 50) + " us, p99 " + pct(store, 99) + " us");

console.log("warm /gh/read (parse+read+render): p50 " + pct(handler, 50) + " us, p99 " + pct(handler, 99) + " us");

console.log("gh calls after the first read: " + (calls - 1));
