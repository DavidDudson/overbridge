import { isJsonObject, type JsonObject, type JsonValue, objectField, stringField } from "./json";
import { Decision, decisionOf } from "./pr-look";
import { countBotUnresolved, type ReviewerView, threadCounts } from "./reviewers";
import type { PrView } from "./top";

/**
 * One GraphQL call per repo for every claimed PR: view, checks, reviewers' reviews and comments, and review threads.
 * It replaces `gh pr view` plus the threads query per workspace. The reply is mapped to `PrView`, the shape
 * `refreshTop` and `classifyPr` already read, so the top cache comes out the same as the per-PR path builds it.
 */

export const PR_FRAGMENT = `fragment F on PullRequest{url title isDraft updatedAt state headRefOid headRefName baseRefName isCrossRepository mergeable mergeStateStatus reviewDecision author{login}
labels(first:20){nodes{name} pageInfo{hasNextPage}}
reviewRequests(first:20){pageInfo{hasNextPage} nodes{requestedReviewer{__typename ...on User{login} ...on Bot{login} ...on Team{name}}}}
latestReviews(first:20){pageInfo{hasNextPage} nodes{author{__typename login} state submittedAt url}}
comments(last:100){pageInfo{hasPreviousPage} nodes{author{__typename login} body createdAt url}}
reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved comments(first:1){nodes{author{__typename login}}}}}
commits(last:1){nodes{commit{committedDate statusCheckRollup{contexts(first:100){pageInfo{hasNextPage} nodes{__typename ...on CheckRun{name status conclusion detailsUrl startedAt completedAt} ...on StatusContext{context state targetUrl}}}}}}}}`;

/** The objects in a GraphQL connection's `nodes`; a null node (a deleted user's) is skipped. */
function nodes(connection: JsonValue | undefined): JsonObject[] {
  const list = isJsonObject(connection) ? connection.nodes : undefined;

  return Array.isArray(list) ? list.filter(isJsonObject) : [];
}

type Check = NonNullable<ReviewerView["statusCheckRollup"]>[number];

type ThreadNodes = Parameters<typeof threadCounts>[0];

const CHECK_KEYS = ["name", "context", "status", "conclusion", "state", "detailsUrl", "targetUrl", "startedAt", "completedAt"] as const;

const check = (node: JsonObject): Check => {
  const out: Check = {};

  for (const key of CHECK_KEYS) {
    const value = stringField(node, key);

    if (value !== undefined) out[key] = value;
  }

  return out;
};

const login = (node: JsonObject): string | undefined => {
  const author = objectField(node, "author");

  return author ? stringField(author, "login") : undefined;
};

const optionalString = (node: JsonObject, key: string): string | undefined => stringField(node, key);

/** The author's account type (`User`, `Bot`), when GitHub gave one. */
const typename = (node: JsonObject): string | undefined => {
  const author = objectField(node, "author");

  return author ? stringField(author, "__typename") : undefined;
};

/** The thread counts under the field names `PrView` uses. */
const threadFields = (threads: ThreadNodes): Pick<PrView, "unresolved" | "humanUnresolved"> => {
  const { unresolved, human } = threadCounts(threads);

  return { unresolved, humanUnresolved: human };
};

/** The author's login and, when the query asked for it, its GraphQL type (`Bot`, `User`). */
const authorOf = (node: JsonObject): { login: string | undefined; type?: string } => {
  const type = stringField(objectField(node, "author") ?? {}, "__typename");

  return type === undefined ? { login: login(node) } : { login: login(node), type };
};

const review = (node: JsonObject): NonNullable<PrView["latestReviews"]>[number] => ({
  author: authorOf(node),
  state: optionalString(node, "state"),
  submittedAt: optionalString(node, "submittedAt"),
  url: optionalString(node, "url"),
});

const comment = (node: JsonObject): NonNullable<PrView["comments"]>[number] => ({
  author: authorOf(node),
  body: optionalString(node, "body"),
  createdAt: optionalString(node, "createdAt"),
  url: optionalString(node, "url"),
});

const thread = (node: JsonObject): ThreadNodes[number] => ({
  isResolved: node.isResolved === true,
  comments: { nodes: nodes(node.comments).map((c) => ({ author: { login: login(c), __typename: typename(c) } })) },
});

/** The node `pageInfo` of the connection `name` on `node`, when it says the page was cut short. */
const cutShort = (connection: JsonValue | undefined, flag: "hasNextPage" | "hasPreviousPage"): boolean => {
  const info = isJsonObject(connection) ? objectField(connection, "pageInfo") : undefined;

  return info?.[flag] === true;
};

/** The head commit of a reply node (the query asks for the last one). */
const headCommit = (node: JsonObject): JsonObject | undefined => objectField(nodes(node.commits)[0] ?? {}, "commit");

/** When the head was last pushed, as near as the reply shows: its commit time, or the first check run on it when that is later. */
function headPushedAt(node: JsonObject, contexts: readonly { startedAt?: string }[]): string | undefined {
  const committed = stringField(headCommit(node) ?? {}, "committedDate");
  const firstCheck = contexts.flatMap((c) => (c.startedAt ? [c.startedAt] : [])).toSorted()[0];

  return [committed, firstCheck].flatMap((t) => (t ? [t] : [])).toSorted().at(-1);
}

/** Whether the head's check list stopped at the query's page. */
export const checksCut = (node: JsonObject): boolean => cutShort(rollup(node), "hasNextPage");

/** The first commit's check contexts of a reply node. */
const rollup = (node: JsonObject): JsonValue | undefined => {
  const commit = headCommit(node);
  const status = commit ? objectField(commit, "statusCheckRollup") : undefined;

  return status?.contexts;
};

/** One reply node as `gh pr view --json ...` would have printed that PR. */
export function mapPr(node: JsonObject): PrView {
  const contexts = nodes(rollup(node)).map(check);

  const requested = nodes(node.reviewRequests).flatMap((r) => {
    const reviewer = objectField(r, "requestedReviewer");

    return reviewer ? [reviewer] : [];
  });

  const reviewRequests = requested.flatMap((r) => {
    const out: NonNullable<PrView["reviewRequests"]>[number] = {};
    const loginName = stringField(r, "login");
    const name = stringField(r, "name");

    if (loginName !== undefined) out.login = loginName;

    if (name !== undefined) out.name = name;

    return [out];
  });

  return {
    url: stringField(node, "url"),
    title: stringField(node, "title"),
    isDraft: node.isDraft === true || node.isDraft === false ? node.isDraft : undefined,
    updatedAt: stringField(node, "updatedAt"),
    state: stringField(node, "state"),
    headRefOid: stringField(node, "headRefOid"),
    headPushedAt: headPushedAt(node, contexts),
    mergeable: stringField(node, "mergeable"),
    mergeStateStatus: stringField(node, "mergeStateStatus"),
    statusCheckRollup: contexts,
    reviewRequests,
    latestReviews: nodes(node.latestReviews).map(review),
    comments: nodes(node.comments).map(comment),
    ...threadFields(nodes(node.reviewThreads).map(thread)),
    botUnresolved: countBotUnresolved(nodes(node.reviewThreads).map(thread)),
    reviewDecision: node.reviewDecision === null ? Decision.None : decisionOf(stringField(node, "reviewDecision")),
    labels: nodes(node.labels).flatMap((l) => {
      const name = stringField(l, "name");

      return name === undefined ? [] : [{ name }];
    }),
    ...author(node),
  };
}

/** The PR's author as `gh pr view --json author` gives it, or nothing for a deleted user. */
const author = (node: JsonObject): Pick<PrView, "author"> => {
  const name = login(node);

  return name === undefined ? {} : { author: { login: name } };
};
