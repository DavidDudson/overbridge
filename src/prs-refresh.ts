import { isJsonObject, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import { mapPr, PR_FRAGMENT } from "./pr-batch";
import { MAX_PAGE_SIZE } from "./prlist-probe";
import { ciFromRollup } from "./pr-look";
import { failingChecks } from "./nudge";
import type { PrRow } from "./pr-rows";
import type { PrView } from "./top";
import { reviewerStatuses } from "./reviewers";
import { stripControl } from "./term";
import type { RunResult } from "./util";

// Reuses the batch fragment, so a PR reads the same here as in a workspace card.

/** The search for up to `pageSize` PRs: GitHub charges about a point per PR asked for, so callers size it to the list. */
const query = (pageSize: number) =>
  `query($q:String!,$m:String!){search(query:$q,type:ISSUE,first:${pageSize}){nodes{...on PullRequest{...F number author{login} reviewDecision isInMergeQueue autoMergeRequest{enabledAt} repository{nameWithOwner} commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}} recent:search(query:$m,type:ISSUE,first:${MERGED_PAGE_SIZE}){nodes{...on PullRequest{number url title state updatedAt mergedAt author{login} repository{nameWithOwner}}}}} ${PR_FRAGMENT}`;

/** How many recently merged PRs the list's last section reads. */
export const MERGED_PAGE_SIZE = 10;

/** How far back the merged section looks. */
export const MERGED_WINDOW_MS = 24 * 3_600_000;

/** The search for what I merged since `now - MERGED_WINDOW_MS` (GitHub takes a date, so it can include a few hours more). */
export const mergedQuery = (orgs: readonly string[], now: number): string =>
  ["is:pr", "is:merged", "author:@me", `merged:>=${new Date(now - MERGED_WINDOW_MS).toISOString().slice(0, 10)}`, ...orgs.map((o) => `user:${o}`), "sort:updated-desc"].join(" ");

/** The search string: your open PRs, narrowed to `orgs` when any are set. */
export const searchQuery = (orgs: readonly string[]): string => ["is:pr", "is:open", "author:@me", ...orgs.map((o) => `user:${o}`), "sort:updated-desc"].join(" ");

/** The `gh api graphql` command for the list, asking for up to `pageSize` PRs. */
export const graphqlCommand = (orgs: readonly string[], pageSize = MAX_PAGE_SIZE, now = Date.now()): string[] => [
  "gh", "api", "graphql", "-f", `query=${query(pageSize)}`, "-f", `q=${searchQuery(orgs)}`, "-f", `m=${mergedQuery(orgs, now)}`,
];

/** GitHub's own rollup state for the PR's last commit, so it matches the Reviews tab and counts every check. */
function rollupState(node: JsonObject): string | undefined {
  const commits = objectField(node, "commits");
  const last = Array.isArray(commits?.nodes) ? commits.nodes[0] : undefined;
  const commit = isJsonObject(last) ? objectField(last, "commit") : undefined;
  const rollup = commit ? objectField(commit, "statusCheckRollup") : undefined;

  return rollup ? stringField(rollup, "state") : undefined;
}

/** The first error GitHub reported, if any. */
function firstError(body: JsonValue): string | undefined {
  const errors = isJsonObject(body) ? body.errors : undefined;
  const first = Array.isArray(errors) ? errors[0] : undefined;

  return isJsonObject(first) ? stringField(first, "message") : undefined;
}

/** GitHub's GraphQL type for an app account: only these can wake a watched workspace, since a person can pick any login. */
const BOT_TYPE = "Bot";

/** Each bot login's newest review or comment time on the PR. */
export function activityOf(view: Pick<PrView, "latestReviews" | "comments">): Record<string, string> {
  const events = [
    ...(view.latestReviews ?? []).map((r) => [r.author, r.submittedAt] as const),
    ...(view.comments ?? []).map((c) => [c.author, c.createdAt] as const),
  ].flatMap(([who, at]) => (who?.type === BOT_TYPE && who.login && at ? [[who.login, at] as const] : []));

  // oldest first, so each login keeps its newest time
  const kept = events.toSorted((a, b) => a[1].localeCompare(b[1]));

  return Object.fromEntries(kept);
}

/** One search node as a row; a node with no URL (GitHub returned it null or as another type) has none. */
function rowOf(node: JsonObject): PrRow[] {
  const url = stringField(node, "url");
  const number = numberField(node, "number");

  if (url === undefined || number === undefined) return [];

  const view = mapPr(node);

  const row: PrRow = {
    repo: stripControl(stringField(objectField(node, "repository") ?? {}, "nameWithOwner") ?? ""),
    number,
    title: stripControl(stringField(node, "title") ?? ""),
    url,
    author: stripControl(stringField(objectField(node, "author") ?? {}, "login") ?? ""),
    draft: node.isDraft === true,
    updatedAt: stringField(node, "updatedAt") ?? "",
    ci: ciFromRollup(rollupState(node)),
    decision: stringField(node, "reviewDecision") ?? "",
    bots: reviewerStatuses(view, url),
  };

  if (view.mergeStateStatus) row.mergeState = view.mergeStateStatus;

  const failing = failingChecks(view.statusCheckRollup ?? []);

  if (failing.length) row.failing = failing;

  if (view.humanUnresolved) row.humanThreads = view.humanUnresolved;

  if (view.botUnresolved) row.botThreads = view.botUnresolved;

  const branch = stringField(node, "headRefName");

  if (branch) row.branch = branch;

  if ((view.reviewRequests ?? []).length > 0) row.reviewRequested = true;

  if (node.isInMergeQueue === true) row.queued = true;

  if (isJsonObject(node.autoMergeRequest)) row.autoMerge = true;

  const mergeable = stringField(node, "mergeable");

  if (mergeable !== undefined) row.mergeable = mergeable;

  if (view.headRefOid) row.head = view.headRefOid;
  const activity = activityOf(view);

  if (Object.keys(activity).length) row.activity = activity;

  return [row];
}

/** A recently merged PR as a row; only its identity and merge time are read. */
function mergedRowOf(node: JsonObject): PrRow[] {
  const url = stringField(node, "url");
  const number = numberField(node, "number");

  if (url === undefined || number === undefined || node.state !== "MERGED") return [];

  return [
    {
      repo: stripControl(stringField(objectField(node, "repository") ?? {}, "nameWithOwner") ?? ""),
      number,
      title: stripControl(stringField(node, "title") ?? ""),
      url,
      author: stripControl(stringField(objectField(node, "author") ?? {}, "login") ?? ""),
      draft: false,
      updatedAt: stringField(node, "mergedAt") ?? stringField(node, "updatedAt") ?? "",
      merged: true,
    },
  ];
}

/** Rows from the search reply. A reply with no `data.search` is a failure of the whole call. */
export function rowsFromGraphql(out: string): PrRow[] {
  let body: JsonValue;

  try {
    body = parseJson(out);
  } catch {
    throw new Error("GitHub reply was not JSON");
  }

  const data = isJsonObject(body) ? objectField(body, "data") : undefined;
  const nodes = data ? objectField(data, "search")?.nodes : undefined;

  if (!Array.isArray(nodes)) throw new Error(firstError(body) ?? "GitHub reply had no search results");

  const recent = data ? objectField(data, "recent")?.nodes : undefined;
  const merged = Array.isArray(recent) ? recent.filter((n): n is JsonObject => isJsonObject(n)).flatMap(mergedRowOf) : [];

  return [...nodes.filter((n): n is JsonObject => isJsonObject(n)).flatMap(rowOf), ...merged];
}

/** Read up to `pageSize` PRs of the list. Throws with `gh`'s message when the call fails with no data. */
export function readMyPrs(orgs: readonly string[], runner: (cmd: string[]) => RunResult, pageSize = MAX_PAGE_SIZE): PrRow[] {
  const r = runner(graphqlCommand(orgs, pageSize));

  // `gh api graphql` exits 1 when any node errors yet still prints the data, so the body decides
  try {
    return rowsFromGraphql(r.stdout);
  } catch (e) {
    if (r.ok) throw e;
    const line = (r.stderr || r.stdout).trim().split("\n")[0];

    throw new Error(`gh api graphql failed: ${line || `exit ${r.code}`}`);
  }
}
