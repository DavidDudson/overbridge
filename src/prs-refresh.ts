import { isJsonObject, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import { checksCut, mapPr, PR_FRAGMENT } from "./pr-batch";
import { MAX_PAGE_SIZE } from "./prlist-probe";
import { failingChecks } from "./nudge";
import { ciOfChecks, isRabbitCheck, pendingChecks } from "./ci-gate";
import type { PrRow } from "./pr-rows";
import type { PrView } from "./top";
import { reviewerStatuses } from "./reviewers";
import { stripControl } from "./term";
import type { AnyRunner, RunResult } from "./util";

// Reuses the batch fragment, so a PR reads the same here as in a workspace card.

/** The search for up to `pageSize` open PRs' ids, plus the recent merges. It asks for no PR details, so it stays fast at any size. */
const query = (pageSize: number) =>
  `query($q:String!,$m:String!){search(query:$q,type:ISSUE,first:${pageSize}){nodes{...on PullRequest{id}}} recent:search(query:$m,type:ISSUE,first:${MERGED_PAGE_SIZE}){nodes{...on PullRequest{number url title state updatedAt mergedAt author{login} repository{nameWithOwner}}}}}`;

/** The details of the PRs with `$ids`, in the shape a row reads. */
const DETAIL_QUERY = `query($ids:[ID!]!){nodes(ids:$ids){...on PullRequest{...F number author{login} reviewDecision isInMergeQueue autoMergeRequest{enabledAt} repository{nameWithOwner} commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}} ${PR_FRAGMENT}`;

/** PRs per detail call: GitHub takes about a second per PR to resolve the fragment, and its gateway gives up (502/504) near 10 s. */
export const PRS_PER_CALL = 4;

/** Detail calls in flight at once. */
export const PARALLEL_CALLS = 4;

/** How many recently merged PRs the list's last section reads. */
export const MERGED_PAGE_SIZE = 10;

/** How far back the merged section looks. */
const MERGED_WINDOW_MS = 24 * 3_600_000;

/** The search for what I merged since `now - MERGED_WINDOW_MS` (GitHub takes a date, so it can include a few hours more). */
export const mergedQuery = (orgs: readonly string[], now: number): string =>
  ["is:pr", "is:merged", "author:@me", `merged:>=${new Date(now - MERGED_WINDOW_MS).toISOString().slice(0, 10)}`, ...orgs.map((o) => `user:${o}`), "sort:updated-desc"].join(" ");

/** The search string: your open PRs, narrowed to `orgs` when any are set. */
export const searchQuery = (orgs: readonly string[]): string => ["is:pr", "is:open", "author:@me", ...orgs.map((o) => `user:${o}`), "sort:updated-desc"].join(" ");

/** The `gh api graphql` search for the list, asking for up to `pageSize` PR ids. */
export const graphqlCommand = (orgs: readonly string[], pageSize = MAX_PAGE_SIZE, now = Date.now()): string[] => [
  "gh", "api", "graphql", "-f", `query=${query(pageSize)}`, "-f", `q=${searchQuery(orgs)}`, "-f", `m=${mergedQuery(orgs, now)}`,
];

/** The `gh api graphql` command for the details of the PRs with `ids`. */
export const detailCommand = (ids: readonly string[]): string[] => ["gh", "api", "graphql", "-f", `query=${DETAIL_QUERY}`, ...ids.flatMap((id) => ["-f", `ids[]=${id}`])];

/** GitHub's own rollup state for the PR's last commit, so it matches the reviews list and counts every check. */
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
    // CodeRabbit's comments are notices (summary, rate limit), never feedback: only its reviews and threads wake the watch
    ...(view.comments ?? []).filter((c) => !isRabbitCheck(c.author?.login)).map((c) => [c.author, c.createdAt] as const),
  ].flatMap(([who, at]) => (who?.type === BOT_TYPE && who.login && at ? [[who.login, at] as const] : []));

  // oldest first, so each login keeps its newest time
  const kept = events.toSorted((a, b) => a[1].localeCompare(b[1]));

  return Object.fromEntries(kept);
}

const nonEmpty = <T>(v: T | undefined): T | undefined => (v ? v : undefined);

const flagged = (on: boolean): true | undefined => (on ? true : undefined);

/** The row fields for its merge state, failing and pending checks and unresolved threads. */
function statusFields(node: JsonObject, view: PrView): Partial<PrRow> {
  const failing = failingChecks(view.statusCheckRollup ?? []);

  return {
    mergeState: nonEmpty(view.mergeStateStatus),
    failing: failing.length ? failing : undefined,
    pending: rollupState(node) === "PENDING" && ciOfChecks(rollupState(node), view.statusCheckRollup ?? []) === "pending" ? pendingChecks(view.statusCheckRollup ?? []) : undefined,
    humanThreads: nonEmpty(view.humanUnresolved),
    botThreads: nonEmpty(view.botUnresolved),
  };
}

/** The row fields for its branches and merge flags. */
const flagFields = (node: JsonObject, view: PrView): Partial<PrRow> => ({
  branch: nonEmpty(stringField(node, "headRefName")),
  base: nonEmpty(stringField(node, "baseRefName")),
  crossRepo: flagged(node.isCrossRepository === true),
  reviewRequested: flagged((view.reviewRequests ?? []).length > 0),
  queued: flagged(node.isInMergeQueue === true),
  autoMerge: flagged(isJsonObject(node.autoMergeRequest)),
  mergeable: stringField(node, "mergeable"),
});

/** The row fields for its head commit and bot activity. */
function headFields(node: JsonObject, view: PrView): Partial<PrRow> {
  const activity = activityOf(view);

  return {
    head: nonEmpty(view.headRefOid),
    headPushedAt: nonEmpty(view.headPushedAt),
    checksCut: flagged(checksCut(node)),
    activity: Object.keys(activity).length ? activity : undefined,
  };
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
    ci: ciOfChecks(rollupState(node), view.statusCheckRollup ?? []),
    decision: stringField(node, "reviewDecision") ?? "",
    bots: reviewerStatuses(view, url),
  };

  for (const fields of [statusFields(node, view), flagFields(node, view), headFields(node, view)]) {
    Object.assign(row, Object.fromEntries(Object.entries(fields).filter(([, v]) => v !== undefined)));
  }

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

/** The reply's JSON body, or a failure naming GitHub's first error. */
function bodyOf(out: string): JsonValue {
  try {
    return parseJson(out);
  } catch {
    throw new Error("GitHub reply was not JSON");
  }
}

/** What the search reads: the open PRs' ids, in search order, and the recent merges as rows. */
export interface SearchResult {
  ids: string[];
  merged: PrRow[];
}

/** The open PRs' ids and the recent merges' rows from the search reply. A reply with no `data.search` is a failure of the whole call. */
export function searchFromGraphql(out: string): SearchResult {
  const body = bodyOf(out);
  const data = isJsonObject(body) ? objectField(body, "data") : undefined;
  const nodes = data ? objectField(data, "search")?.nodes : undefined;

  if (!Array.isArray(nodes)) {
    throw new Error(firstError(body) ?? "GitHub reply had no search results");
  }

  const ids = nodes.flatMap((n) => {
    const id = isJsonObject(n) ? stringField(n, "id") : undefined;

    return id === undefined ? [] : [id];
  });

  const recent = data ? objectField(data, "recent")?.nodes : undefined;
  const merged = Array.isArray(recent) ? recent.filter((n): n is JsonObject => isJsonObject(n)).flatMap(mergedRowOf) : [];

  return { ids, merged };
}

/** Rows from a detail reply. A reply with no `data.nodes` is a failure of the whole call. */
export function rowsFromDetails(out: string): PrRow[] {
  const body = bodyOf(out);
  const data = isJsonObject(body) ? objectField(body, "data") : undefined;
  const nodes = data?.nodes;

  if (!Array.isArray(nodes)) {
    throw new Error(firstError(body) ?? "GitHub reply had no pull requests");
  }

  return nodes.filter((n): n is JsonObject => isJsonObject(n)).flatMap(rowOf);
}

/** Which of the read's calls failed, named in its error. */
const ReadStep = { Search: "search", Details: "details" } as const;

type ReadStep = (typeof ReadStep)[keyof typeof ReadStep];

/** Parse a `gh api graphql` reply, or throw naming the `step`. `gh` exits 1 when any node errors yet still prints the data, so the body decides. */
function parseReply<T>(r: RunResult, parse: (out: string) => T, step: ReadStep): T {
  try {
    return parse(r.stdout);
  } catch (e) {
    if (r.ok) {
      throw e;
    }

    const line = (r.stderr || r.stdout).trim().split("\n")[0];

    throw new Error(`gh api graphql failed: ${line || `exit ${r.code}`} (${step})`);
  }
}

/** The rows of the PRs with `ids`. GitHub answers a busy moment with a 502 or 504, so a failed call is tried once more before the read fails. */
async function detailRows(ids: readonly string[], runner: AnyRunner): Promise<PrRow[]> {
  const once = async () => parseReply(await runner(detailCommand(ids)), rowsFromDetails, ReadStep.Details);

  try {
    return await once();
  } catch {
    return once();
  }
}

/** `items` in runs of `size`. */
const chunks = <T>(items: readonly T[], size: number): T[][] =>
  Array.from({ length: Math.ceil(items.length / size) }, (_, i) => items.slice(i * size, (i + 1) * size));

/**
 * Read up to `pageSize` PRs of the list: one search for the ids, then the details `PRS_PER_CALL` at a time,
 * `PARALLEL_CALLS` calls at once, in search order. Throws with `gh`'s message when the search, or a detail call twice, fails with no data.
 */
export async function readMyPrs(orgs: readonly string[], runner: AnyRunner, pageSize = MAX_PAGE_SIZE): Promise<PrRow[]> {
  const { ids, merged } = parseReply(await runner(graphqlCommand(orgs, pageSize)), searchFromGraphql, ReadStep.Search);

  const open = await chunks(chunks(ids, PRS_PER_CALL), PARALLEL_CALLS).reduce<Promise<PrRow[]>>(async (done, wave) => {
    // wait for the wave before so no more than PARALLEL_CALLS run at once
    const before = await done;
    const replies = await Promise.all(wave.map((part) => detailRows(part, runner)));

    return [...before, ...replies.flat()];
  }, Promise.resolve([]));

  return [...open, ...merged];
}
