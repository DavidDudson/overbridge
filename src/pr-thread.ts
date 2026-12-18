import { registeredSlug } from "./config";
import { audit, type Refuse, refuser } from "./audit";
import { AuditAction } from "./history";
import { holdings } from "./commands";
import { localStacks } from "./stack";
import { getWorkspace, readState } from "./state";
import { realGh, type Gh } from "./review-post";
import { isJsonObject, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import { realPath, isInside, UNRESOLVABLE, wsDir, wsTmpPath } from "./paths";
import { statSync } from "node:fs";

/**
 * `overbridge pr reply|resolve <thread-id>`: answer or resolve a review thread that a bot opened, on a PR this workspace claims.
 * Thread ids come from the GraphQL listing in the resolve-feedback skill. A thread any other person wrote in is refused, and so is
 * a review environment's workspace, which posts nothing. Every run is in the workspace's history; the reply text is not.
 */

/** GitHub's limit on a comment body. */
const MAX_BODY = 65_536;

const THREAD_ID_RE = /^[A-Za-z0-9_=-]{8,200}$/;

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
  /** Every comment's author: `type` is GitHub's `__typename` (`Bot`, `User`, ...); a deleted account has none. `ours` is a reply this command posted (it carries `REPLY_MARKER`). */
  comments: { login: string; type: string; ours: boolean }[];
  /** More comments exist than were read. */
  truncated: boolean;
}

/** What a workspace holds, for matching a thread to it: its repos' slugs and the PRs and branches each covers. */
export interface Held {
  slug: string;
  prs: ReadonlySet<number>;
  branches: ReadonlySet<string>;
}

/** Ends every reply this command posts, so a later run can tell it from something the user typed with the same login. Invisible in the rendered comment. */
export const REPLY_MARKER = "<!-- overbridge:audited-reply -->";

export const ThreadOp = { Reply: "reply", Resolve: "resolve" } as const;

export type ThreadOp = (typeof ThreadOp)[keyof typeof ThreadOp];

/** Why `op` on this thread is refused, or undefined when allowed. Pure. */
export function threadRefusal(t: ThreadFacts, held: readonly Held[], op: ThreadOp): string | undefined {
  const mine = held.find((h) => h.slug.toLowerCase() === t.slug.toLowerCase() && (h.prs.has(t.pr) || (!t.fork && h.branches.has(t.headRef))));

  if (!mine) return `${t.slug}#${t.pr} is not a PR this workspace claims`;

  if (t.truncated || t.comments.length === 0) return "could not read the whole thread; refusing";

  const first = t.comments[0]!;

  if (first.type !== "Bot") return `the thread was opened by ${first.login || "someone"}, not a bot; answer it yourself or ask the user`;

  // the signed-in user's own comments count as a person's unless this command posted them: the user may have asked a question in the thread
  const other = t.comments.find((c) => c.type !== "Bot" && !(c.ours && c.login === t.viewer));

  if (other) return `${other.login || "a person"} wrote in this thread; a human thread is the user's to answer and resolve`;

  if (op === ThreadOp.Resolve && t.isResolved) return "already resolved";

  return undefined;
}

const THREAD_QUERY = `query($id:ID!){ viewer{ login } node(id:$id){ __typename ... on PullRequestReviewThread{ id isResolved
  pullRequest{ number headRefName isCrossRepository repository{ nameWithOwner } }
  comments(first:100){ totalCount nodes{ body author{ login __typename } } } } } }`;

export type ThreadRead = { thread: ThreadFacts } | { error: string };

/** Read a thread through `gh`; an error message when GitHub did not return a review thread by that id. */
export function readThread(gh: Gh, id: string): ThreadRead {
  const r = gh(["api", "graphql", "-f", `query=${THREAD_QUERY}`, "-f", `id=${id}`]);

  if (!r.ok) return { error: `could not read the thread: ${(r.stderr || r.stdout).trim().split("\n")[0] || "gh failed"}` };
  let parsed: JsonValue;

  try {
    parsed = parseJson(r.stdout);
  } catch {
    return { error: "could not read the thread: gh printed no JSON" };
  }

  const thread = isJsonObject(parsed) ? threadFrom(parsed) : undefined;

  return thread ? { thread } : { error: `${id} is not a pull request review thread id` };
}

const commentFrom = (n: JsonValue): ThreadFacts["comments"][number] => {
  const author = isJsonObject(n) ? objectField(n, "author") : undefined;

  return { login: (author && stringField(author, "login")) || "", type: (author && stringField(author, "__typename")) || "", ours: (isJsonObject(n) ? stringField(n, "body") ?? "" : "").trimEnd().endsWith(REPLY_MARKER) };
};

const stringIn = (o: JsonObject | undefined, key: string, field: string): string | undefined => {
  const inner = o && objectField(o, key);

  return inner ? stringField(inner, field) : undefined;
};

const prFacts = (pr: JsonObject): Pick<ThreadFacts, "pr" | "headRef" | "fork"> => ({
  pr: numberField(pr, "number") ?? 0,
  headRef: stringField(pr, "headRefName") ?? "",
  fork: pr.isCrossRepository !== false,
});

/** The thread in a parsed GraphQL answer, or undefined when the node is not a review thread. */
function threadFrom(parsed: JsonObject): ThreadFacts | undefined {
  const data = objectField(parsed, "data");
  const node = data && objectField(data, "node");
  const pr = node && objectField(node, "pullRequest");
  const comments = node && objectField(node, "comments");
  const slug = stringIn(pr, "repository", "nameWithOwner");
  const viewer = stringIn(data, "viewer", "login");
  const list = comments?.nodes;
  const nodeId = node && stringField(node, "id");

  if (!node || stringField(node, "__typename") !== "PullRequestReviewThread" || !pr || !comments || !slug || !viewer || !nodeId || !Array.isArray(list)) {
    return undefined;
  }

  return {
    id: nodeId,
    isResolved: node.isResolved === true,
    slug,
    ...prFacts(pr),
    viewer,
    comments: list.map(commentFrom),
    truncated: (numberField(comments, "totalCount") ?? Number.POSITIVE_INFINITY) > list.length,
  };
}

/** What each repo of `ws` holds: the PRs and branches its claim covers, stacks widened. */
function heldBy(ws: string): Held[] {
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
  /** Told the PR a thread action changed, so its context bundle can be read again in the same call. */
  touched?: (slug: string, pr: number) => void;
}

export const defaultThreadDeps = (): ThreadDeps => ({ gh: realGh, held: heldBy, isReview: (ws) => !!readState().workspaces[ws]?.review, record: audit });

const REPLY = `mutation($id:ID!,$body:String!){ addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$id,body:$body}){ comment{ url } } }`;
const RESOLVE = `mutation($id:ID!){ resolveReviewThread(input:{threadId:$id}){ thread{ isResolved } } }`;

/** The trimmed reply text; refuses a reply with none or too much. */
function replyText(refuse: Refuse, op: ThreadOp, body: string | undefined): string | undefined {
  const text = op === ThreadOp.Reply ? body?.trim() : undefined;

  if (op === ThreadOp.Reply && !text) refuse("a reply needs text: --body or --body-file");

  if (text && text.length > MAX_BODY - REPLY_MARKER.length - 1) refuse(`the reply is longer than GitHub's ${MAX_BODY} characters`);

  return text;
}

/** Reply to (`body` given) or resolve a bot's review thread for `ws`. Fails with the reason when it may not; returns what it did. */
export function threadAction(ws: string, op: ThreadOp, id: string, body: string | undefined, deps: ThreadDeps = defaultThreadDeps()): string {
  const action = op === ThreadOp.Reply ? AuditAction.PrReply : AuditAction.PrResolve;
  let target = id;
  const refuse: Refuse = refuser(deps.record, ws, action, () => target);

  if (!THREAD_ID_RE.test(id)) refuse("expected a review thread id (the `threadId` of the resolve-feedback listing)");

  if (deps.isReview(ws)) refuse("this is a review environment: nothing is posted to GitHub from here; hold the feedback and the user posts it");

  const text = replyText(refuse, op, body);

  const read = readThread(deps.gh, id);

  if ("error" in read) refuse(read.error);
  const { thread } = read;

  target = `${thread.slug}#${thread.pr} ${id}`;
  const why = threadRefusal(thread, deps.held(ws), op);

  if (why) refuse(why);

  const sent = text
    ? deps.gh(["api", "graphql", "-f", `query=${REPLY}`, "-f", `id=${id}`, "-f", `body=${text}\n\n${REPLY_MARKER}`])
    : deps.gh(["api", "graphql", "-f", `query=${RESOLVE}`, "-f", `id=${id}`]);

  if (!sent.ok) refuse(`GitHub refused: ${(sent.stderr || sent.stdout).trim().split("\n")[0] || "gh failed"}`);

  deps.record(ws, action, target, true, text ? `${text.length} characters` : undefined);
  deps.touched?.(thread.slug, thread.pr);

  return text ? `replied on ${target}` : `resolved ${target}`;
}

/** Where a `--body-file` may be read from: this workspace's folder and its scratch folder. Never anywhere else, so the command cannot post a file the guard keeps from the agent. */
export function bodyFileRefusal(ws: string, path: string): string | undefined {
  const file = realPath(path);

  if (file === UNRESOLVABLE) return `${path} cannot be read`;

  const roots = [realPath(wsDir(ws)), realPath(wsTmpPath(ws))].filter((r) => r !== UNRESOLVABLE);

  if (!roots.some((r) => isInside(file, r))) return `--body-file must be inside this workspace's folder or its scratch folder; ${path} is not`;

  let size: ReturnType<typeof statSync>;

  try {
    size = statSync(file);
  } catch {
    return `${path} cannot be read`;
  }

  if (!size.isFile()) return `${path} is not a file`;

  return size.size > MAX_BODY * 4 ? `${path} is larger than a comment can be` : undefined;
}
