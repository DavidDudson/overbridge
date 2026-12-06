import { registeredSlug } from "./config";
import { audit, AuditAction } from "./audit";
import { holdings } from "./commands";
import { localStacks } from "./stack";
import { getWorkspace, readState } from "./state";
import { realGh, type Gh } from "./review-post";
import { isJsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import { fail } from "./util";

/**
 * `overbridge pr reply|resolve <thread-id>`: answer or resolve a review thread that a bot opened, on a PR this workspace claims.
 * Thread ids come from the GraphQL listing in the resolve-feedback skill. A thread any other person wrote in is refused, and so is
 * a review environment's workspace, which posts nothing. Every run is in the workspace's history; the reply text is not.
 */

/** GitHub's limit on a comment body. */
export const MAX_BODY = 65_536;

export interface ThreadFacts {
  id: string;
  isResolved: boolean;
  /** `owner/name` of the PR's repository and its number, head branch, and whether the head lives in a fork. */
  slug: string;
  pr: number;
  headRef: string;
  fork: boolean;
  /** Who `gh` is signed in as: the replies this command made are theirs. */
  viewer: string;
  /** Every comment's author: `type` is GitHub's `__typename` (`Bot`, `User`, ...); a deleted account has none. */
  comments: { login: string; type: string }[];
  /** More comments exist than were read. */
  truncated: boolean;
}

/** What a workspace holds, for matching a thread to it: its repos' slugs and the PRs and branches each covers. */
export interface Held {
  slug: string;
  prs: ReadonlySet<number>;
  branches: ReadonlySet<string>;
}

export const Op = { Reply: "reply", Resolve: "resolve" } as const;

export type Op = (typeof Op)[keyof typeof Op];

/** Why `op` on this thread is refused, or undefined when allowed. Pure. */
export function threadRefusal(t: ThreadFacts, held: readonly Held[], op: Op): string | undefined {
  const mine = held.find((h) => h.slug.toLowerCase() === t.slug.toLowerCase() && (h.prs.has(t.pr) || (!t.fork && h.branches.has(t.headRef))));

  if (!mine) return `${t.slug}#${t.pr} is not a PR this workspace claims`;

  if (t.truncated || t.comments.length === 0) return "could not read the whole thread; refusing";

  const first = t.comments[0]!;

  if (first.type !== "Bot") return `the thread was opened by ${first.login || "someone"}, not a bot; answer it yourself or ask the user`;

  const other = t.comments.find((c) => c.type !== "Bot" && c.login !== t.viewer);

  if (other) return `${other.login || "a person"} wrote in this thread; a human thread is the user's to answer and resolve`;

  if (op === Op.Resolve && t.isResolved) return "already resolved";

  return undefined;
}

const THREAD_QUERY = `query($id:ID!){ viewer{ login } node(id:$id){ __typename ... on PullRequestReviewThread{ id isResolved
  pullRequest{ number headRefName isCrossRepository repository{ nameWithOwner } }
  comments(first:100){ totalCount nodes{ author{ login __typename } } } } } }`;

/** Read a thread through `gh`; a message when GitHub did not return a review thread by that id. */
export type ThreadRead = { thread: ThreadFacts } | { error: string };

export function readThread(gh: Gh, id: string): ThreadRead {
  const r = gh(["api", "graphql", "-f", `query=${THREAD_QUERY}`, "-f", `id=${id}`]);

  if (!r.ok) return { error: `could not read the thread: ${(r.stderr || r.stdout).trim().split("\n")[0] || "gh failed"}` };
  let parsed: JsonValue;

  try {
    parsed = parseJson(r.stdout);
  } catch {
    return { error: "could not read the thread: gh printed no JSON" };
  }

  const data = isJsonObject(parsed) ? objectField(parsed, "data") : undefined;
  const node = data && objectField(data, "node");
  const pr = node && objectField(node, "pullRequest");
  const comments = node && objectField(node, "comments");
  const slug = pr && objectField(pr, "repository") && stringField(objectField(pr, "repository")!, "nameWithOwner");
  const viewer = data && objectField(data, "viewer") && stringField(objectField(data, "viewer")!, "login");
  const list = comments?.nodes;
  const nodeId = node && stringField(node, "id");

  if (!node || stringField(node, "__typename") !== "PullRequestReviewThread" || !pr || !comments || !slug || !viewer || !nodeId || !Array.isArray(list)) {
    return { error: `${id} is not a pull request review thread id` };
  }

  const thread: ThreadFacts = {
    id: nodeId,
    isResolved: node.isResolved === true,
    slug,
    pr: numberField(pr, "number") ?? 0,
    headRef: stringField(pr, "headRefName") ?? "",
    fork: pr.isCrossRepository !== false,
    viewer,
    comments: list.map((n) => {
      const author = isJsonObject(n) ? objectField(n, "author") : undefined;

      return { login: (author && stringField(author, "login")) || "", type: (author && stringField(author, "__typename")) || "" };
    }),
    truncated: (numberField(comments, "totalCount") ?? Number.POSITIVE_INFINITY) > list.length,
  };

  return { thread };
}

/** What each repo of `ws` holds: the PRs and branches its claim covers, stacks widened. */
export function heldBy(ws: string): Held[] {
  return Object.entries(getWorkspace(readState(), ws).repos).flatMap(([repo, claim]) => {
    const slug = registeredSlug(repo);

    if (!slug) return [];
    const c = holdings(repo, localStacks(repo))(ws, claim);

    return [{ slug, prs: c.prs, branches: c.branches }];
  });
}

export interface ThreadDeps {
  gh: Gh;
  held: (ws: string) => Held[];
  isReview: (ws: string) => boolean;
  record: typeof audit;
}

export const defaultThreadDeps = (): ThreadDeps => ({ gh: realGh, held: heldBy, isReview: (ws) => !!readState().workspaces[ws]?.review, record: audit });

const REPLY = `mutation($id:ID!,$body:String!){ addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$id,body:$body}){ comment{ url } } }`;
const RESOLVE = `mutation($id:ID!){ resolveReviewThread(input:{threadId:$id}){ thread{ isResolved } } }`;

/** Reply to (`body` given) or resolve a bot's review thread for `ws`. Fails with the reason when it may not; returns what it did. */
export function threadAction(ws: string, op: Op, id: string, body: string | undefined, deps: ThreadDeps = defaultThreadDeps()): string {
  const action = op === Op.Reply ? AuditAction.PrReply : AuditAction.PrResolve;
  let target = id;

  const refuse = (why: string): never => {
    deps.record(ws, action, target, false, why);

    return fail(why);
  };

  if (!/^[A-Za-z0-9_=-]{8,200}$/.test(id)) refuse("expected a review thread id (the `threadId` of the resolve-feedback listing)");

  if (deps.isReview(ws)) refuse("this is a review environment: nothing is posted to GitHub from here; hold the feedback and the user posts it");

  if (op === Op.Reply && (body === undefined || !body.trim())) refuse("a reply needs text: --body or --body-file");

  if (op === Op.Reply && body!.length > MAX_BODY) refuse(`the reply is longer than GitHub's ${MAX_BODY} characters`);

  const read = readThread(deps.gh, id);

  if ("error" in read) return refuse(read.error);
  const { thread } = read;

  target = `${thread.slug}#${thread.pr} ${id}`;
  const why = threadRefusal(thread, deps.held(ws), op);

  if (why) refuse(why);

  const sent =
    op === Op.Reply ? deps.gh(["api", "graphql", "-f", `query=${REPLY}`, "-f", `id=${id}`, "-f", `body=${body}`]) : deps.gh(["api", "graphql", "-f", `query=${RESOLVE}`, "-f", `id=${id}`]);

  if (!sent.ok) refuse(`GitHub refused: ${(sent.stderr || sent.stdout).trim().split("\n")[0] || "gh failed"}`);

  deps.record(ws, action, target, true, op === Op.Reply ? `${body!.length} characters` : undefined);

  return op === Op.Reply ? `replied on ${target}` : `resolved ${target}`;
}
