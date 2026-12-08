import { isJsonObject, isJsonString, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import { CheckBucket, newestPerName, rowOf } from "./pr-checks";
import { runIds } from "./ci-checks";
import { type Parsed } from "./gh-bulk";

/**
 * The PR context bundle: everything an agent rebuilds by hand when it picks a PR up (unresolved review threads with their text and
 * diff hunk, review summaries, failing checks with a log tail, conflict facts), read once and kept on the server so a later read
 * costs no GitHub call. Pure: the query, its parser, the conflict reader (over an injected git), the freshness rule and the render.
 * `pr-context-store.ts` keeps it and `pr-context-run.ts` is the client; `pr-status.ts` (`pr status`) reads the same `PrContext`.
 */

export const CONTEXT_VERSION = 2;

/** Threads read per PR, and comments kept per thread: a PR with more is cut and says so in `truncated`. */
export const MAX_THREADS = 100;
export const MAX_COMMENTS = 50;

export interface ContextComment {
  id: string;
  author: string;
  /** GitHub's account type: a Copilot or CodeRabbit comment is `Bot`. */
  bot: boolean;
  body: string;
  createdAt: string;
  updatedAt: string;
}

export interface ContextThread {
  /** The id `overbridge pr reply|resolve` takes. */
  id: string;
  path: string;
  line?: number;
  outdated: boolean;
  /** The diff hunk the thread is on, from its first comment. */
  hunk: string;
  /** Who started it and whether that was a bot. */
  author: string;
  bot: boolean;
  comments: ContextComment[];
}

export interface ContextReview {
  id: string;
  author: string;
  bot: boolean;
  /** `APPROVED`, `CHANGES_REQUESTED`, `COMMENTED`, ... */
  state: string;
  body: string;
  submittedAt: string;
}

export interface FailingCheck {
  name: string;
  state: string;
  link: string;
  /** The last lines of the failing step; absent when the log could not be read (see `logError`). */
  logTail?: string;
  logError?: string;
}

/** A check as `pr status` groups them: every row of the last commit's rollup, whatever its state. */
export interface ContextCheck {
  name: string;
  bucket: CheckBucket;
  link: string;
}

/** A reviewer a review is still asked of (a Copilot or CodeRabbit run in flight shows here). */
export interface ContextReviewer {
  /** A user or bot login, or a team's name. */
  login: string;
  bot: boolean;
}

export interface ConflictFacts {
  /** False when the commits are not in the server's clone, so nothing below was measured. */
  known: boolean;
  /** Commits the base has that the head lacks. */
  behind?: number;
  /** Commits the head has that the base lacks. */
  ahead?: number;
  /** A merge of base into head would conflict. */
  conflicts?: boolean;
  /** The files it would conflict in. */
  files?: string[];
  reason?: string;
}

export interface PrContext {
  v: typeof CONTEXT_VERSION;
  /** owner/name. */
  slug: string;
  pr: number;
  title: string;
  state: string;
  url: string;
  headSha: string;
  baseRef: string;
  /** The base commit the conflict facts were measured against. */
  baseSha: string;
  mergeable: string;
  mergeStateStatus: string;
  /** Rolled-up check state: `SUCCESS`, `FAILURE`, `PENDING` or `NONE`. */
  checks: string;
  /** The PR's own `updatedAt`: every comment, review and push moves it. */
  updatedAt: string;
  /** When this bundle was read (ms since epoch). */
  builtAt: number;
  /** Head sha plus the newest thread, comment and review time: what a rebuild is decided on. */
  key: string;
  threads: ContextThread[];
  reviews: ContextReview[];
  /** Reviews requested and not yet given. */
  requested: ContextReviewer[];
  /** Every check of the last commit; `failing` holds the failed ones' logs. */
  rows: ContextCheck[];
  failing: FailingCheck[];
  conflict: ConflictFacts;
  /** What was cut short: `threads`, `comments`, `reviews`, `checks`. */
  truncated: string[];
}

/** The GraphQL query: one call per PR. Resolved threads are read only as a count, so they never cost text. */
export const CONTEXT_QUERY = `query($owner:String!,$name:String!,$pr:Int!){
repository(owner:$owner,name:$name){ pullRequest(number:$pr){
title state url headRefOid baseRefName baseRefOid mergeable mergeStateStatus updatedAt
reviewThreads(first:${MAX_THREADS}){ pageInfo{hasNextPage} nodes{ id isResolved isOutdated path line originalLine
comments(first:${MAX_COMMENTS}){ pageInfo{hasNextPage} nodes{ id body createdAt updatedAt diffHunk author{__typename login} } } } }
reviews(last:30){ pageInfo{hasPreviousPage} nodes{ id state body submittedAt author{__typename login} } }
reviewRequests(first:20){ pageInfo{hasNextPage} nodes{ requestedReviewer{ __typename ...on User{login} ...on Bot{login} ...on Team{name} } } }
commits(last:1){ nodes{ commit{ statusCheckRollup{ contexts(first:100){ pageInfo{hasNextPage} nodes{ __typename ...on CheckRun{name status conclusion detailsUrl startedAt completedAt} ...on StatusContext{context state targetUrl} } } } } } }
} }
rateLimit{cost remaining resetAt} }`;

const nodesOf = (v: JsonValue | undefined): JsonObject[] => {
  const list = isJsonObject(v) && Array.isArray(v.nodes) ? v.nodes : [];

  return list.filter(isJsonObject);
};

const hasMore = (v: JsonValue | undefined, flag: "hasNextPage" | "hasPreviousPage"): boolean => (isJsonObject(v) ? objectField(v, "pageInfo")?.[flag] === true : false);

interface Author {
  login: string;
  bot: boolean;
}

const authorOf = (node: JsonObject): Author => {
  const a = objectField(node, "author");

  return { login: (a && stringField(a, "login")) || "ghost", bot: a !== undefined && stringField(a, "__typename") === "Bot" };
};

const commentOf = (node: JsonObject): ContextComment => {
  const { login, bot } = authorOf(node);

  return { id: stringField(node, "id") ?? "", author: login, bot, body: stringField(node, "body") ?? "", createdAt: stringField(node, "createdAt") ?? "", updatedAt: stringField(node, "updatedAt") ?? "" };
};

/** The check contexts of the last commit, as the rows `pr-checks` shows (newest run per name). */
function checkRows(pull: JsonObject, truncated: string[]) {
  const commit = objectField(nodesOf(pull.commits)[0] ?? {}, "commit");
  const rollup = commit ? objectField(commit, "statusCheckRollup") : undefined;

  if (hasMore(rollup?.contexts, "hasNextPage")) truncated.push("checks");

  const contexts = nodesOf(rollup?.contexts).map((n) => ({
    name: stringField(n, "name"),
    context: stringField(n, "context"),
    status: stringField(n, "status"),
    conclusion: stringField(n, "conclusion"),
    state: stringField(n, "state"),
    detailsUrl: stringField(n, "detailsUrl"),
    targetUrl: stringField(n, "targetUrl"),
    startedAt: stringField(n, "startedAt"),
  }));

  return newestPerName(contexts).map(rowOf);
}

/** `SUCCESS`, `FAILURE`, `PENDING` or `NONE` for a set of rows. */
export function rollupOf(rows: readonly { bucket: CheckBucket }[]): string {
  if (rows.length === 0) return "NONE";

  if (rows.some((r) => r.bucket === CheckBucket.Fail || r.bucket === CheckBucket.Cancel)) return "FAILURE";

  return rows.some((r) => r.bucket === CheckBucket.Pending) ? "PENDING" : "SUCCESS";
}

/** What the query reads, before the log tails and the conflict facts (which need more than GitHub's reply) are added. */
export type RawContext = Omit<PrContext, "failing" | "conflict" | "builtAt" | "key" | "rows"> & { rows: ReturnType<typeof checkRows> };

/** The newest time among the threads', comments' and reviews' own stamps: moves on any reply, edit or review. */
const newest = (stamps: readonly string[]): string => stamps.reduce((a, b) => (a > b ? a : b), "");

/** The cache key: head sha, then the newest thread, comment and review time. */
export const contextKeyOf = (headSha: string, threads: readonly ContextThread[], reviews: readonly ContextReview[]): string =>
  headSha + ":" + newest([...threads.flatMap((t) => t.comments.map((c) => c.updatedAt)), ...reviews.map((r) => r.submittedAt)]);

/** One reply of `CONTEXT_QUERY`. A PR GitHub does not have throws, so it is never cached as empty. */
export function parseContext(out: string, slug: string, pr: number): Parsed<RawContext> {
  const body = parseJson(out);
  const root = isJsonObject(body) ? body : {};
  const data = objectField(root, "data");
  const pull = objectField(objectField(data ?? {}, "repository") ?? {}, "pullRequest");

  if (!data || !pull) {
    const errors = Array.isArray(root.errors) ? root.errors.filter(isJsonObject) : [];

    throw new Error((errors[0] && stringField(errors[0], "message")) || "GitHub has no PR " + slug + "#" + pr);
  }

  const truncated: string[] = [];

  if (hasMore(pull.reviewThreads, "hasNextPage")) truncated.push("threads");

  if (hasMore(pull.reviews, "hasPreviousPage")) truncated.push("reviews");

  const threads = nodesOf(pull.reviewThreads).flatMap((t): ContextThread[] => {
    if (t.isResolved === true) return [];

    if (hasMore(t.comments, "hasNextPage") && !truncated.includes("comments")) truncated.push("comments");
    const comments = nodesOf(t.comments);
    const first = comments[0];
    const { login, bot } = first ? authorOf(first) : { login: "ghost", bot: false };
    const line = numberField(t, "line") ?? numberField(t, "originalLine");

    const thread: ContextThread = {
      id: stringField(t, "id") ?? "",
      path: stringField(t, "path") ?? "",
      outdated: t.isOutdated === true,
      hunk: (first && stringField(first, "diffHunk")) || "",
      author: login,
      bot,
      comments: comments.map(commentOf),
    };

    if (line !== undefined) thread.line = line;

    return [thread];
  });

  const reviews = nodesOf(pull.reviews).flatMap((r): ContextReview[] => {
    const { login, bot } = authorOf(r);
    const state = stringField(r, "state") ?? "";

    // a pending review is the user's own unsent draft
    return state === "PENDING" ? [] : [{ id: stringField(r, "id") ?? "", author: login, bot, state, body: stringField(r, "body") ?? "", submittedAt: stringField(r, "submittedAt") ?? "" }];
  });

  const requested = nodesOf(pull.reviewRequests).flatMap((n): ContextReviewer[] => {
    const who = objectField(n, "requestedReviewer");
    const login = who && (stringField(who, "login") ?? stringField(who, "name"));

    return login ? [{ login, bot: stringField(who, "__typename") === "Bot" }] : [];
  });

  const rows = checkRows(pull, truncated);
  const rate = objectField(data, "rateLimit") ?? {};
  const headSha = stringField(pull, "headRefOid") ?? "";

  const value: RawContext = {
    v: CONTEXT_VERSION,
    slug,
    pr,
    title: stringField(pull, "title") ?? "",
    state: stringField(pull, "state") ?? "",
    url: stringField(pull, "url") ?? "",
    headSha,
    baseRef: stringField(pull, "baseRefName") ?? "",
    baseSha: stringField(pull, "baseRefOid") ?? "",
    mergeable: stringField(pull, "mergeable") ?? "",
    mergeStateStatus: stringField(pull, "mergeStateStatus") ?? "",
    checks: rollupOf(rows),
    updatedAt: stringField(pull, "updatedAt") ?? "",
    threads,
    reviews,
    requested,
    truncated,
    rows,
  };

  const parsed: Parsed<RawContext> = { value };
  const cost = numberField(rate, "cost");
  const remaining = numberField(rate, "remaining");
  const resetAt = stringField(rate, "resetAt");

  if (cost !== undefined) parsed.cost = cost;

  if (remaining !== undefined) parsed.remaining = remaining;

  if (resetAt !== undefined) parsed.resetAt = resetAt;

  return parsed;
}

/** The failing rows (a cancelled run counts) that have a log to read. */
export const failingRows = (rows: RawContext["rows"]) => rows.filter((r) => r.bucket === CheckBucket.Fail || r.bucket === CheckBucket.Cancel);

/** The run or job id of a check, when its link is an Actions page. */
export const logTargetOf = (link: string): { job: string } | { run: string } | undefined => {
  const ids = runIds(link);

  return ids === undefined ? undefined : ids.job === undefined ? { run: ids.run } : { job: ids.job };
};

export interface GitResult {
  ok: boolean;
  stdout: string;
}

/** Runs git in the server's clone of the repo. */
export type GitRunner = (args: string[]) => GitResult;

/**
 * Behind and ahead of the base, and the files a merge of the base into the head would conflict in. Measured by commit id on the
 * clone's own objects, so no ref has to be current and no worktree is touched; the commits missing from the clone say so.
 */
export function conflictOf(git: GitRunner, baseSha: string, headSha: string): ConflictFacts {
  if (!/^[0-9a-f]{40}$/.test(baseSha) || !/^[0-9a-f]{40}$/.test(headSha)) return { known: false, reason: "GitHub gave no commit ids" };

  for (const sha of [baseSha, headSha]) {
    if (!git(["cat-file", "-e", sha + "^{commit}"]).ok) return { known: false, reason: "commit " + sha.slice(0, 8) + " is not in the server's clone yet" };
  }

  const counts = git(["rev-list", "--left-right", "--count", baseSha + "..." + headSha]);
  const [behind, ahead] = counts.stdout.trim().split(/\s+/).map(Number);

  if (!counts.ok || behind === undefined || ahead === undefined || Number.isNaN(behind) || Number.isNaN(ahead)) return { known: false, reason: "git rev-list failed" };

  const merged = git(["merge-tree", "--write-tree", "--name-only", "--no-messages", baseSha, headSha]);

  // exit 0 is a clean merge, 1 a conflicted one; the first line is the tree, the rest the conflicted files
  if (merged.ok) return { known: true, behind, ahead, conflicts: false, files: [] };
  const lines = merged.stdout.split("\n").map((l) => l.trim()).filter(Boolean);
  const files = lines.slice(1);

  return files.length === 0 ? { known: false, behind, ahead, reason: "git merge-tree failed" } : { known: true, behind, ahead, conflicts: true, files };
}

/** What the shared item store knows of a PR, cheap and already current for a claimed one. */
export interface ContextProbe {
  /** When the store last read the PR (ms since epoch). */
  at?: number;
  headSha?: string;
  updatedAt?: string;
  checks?: string;
  mergeStateStatus?: string;
  /** Merged or closed: nothing about it changes any more. */
  immutable: boolean;
}

/** How long a bundle is served when the store knows nothing of the PR to compare with. */
export const UNPROBED_TTL_MS = 120_000;

/**
 * Whether `bundle` still answers (`dirty`: a write the server knows of since it was read). A write drops it and a finished PR never expires. Otherwise it is served for UNPROBED_TTL_MS, and
 * past that only while the store, having looked at the PR since the bundle was read, still sees the same head, update time and check
 * state (a store that has not looked since knows nothing newer).
 */
export function isFresh(bundle: PrContext, probe: ContextProbe | undefined, dirty: boolean, now: number): boolean {
  if (dirty) return false;

  if (bundle.state !== "OPEN" && (probe?.immutable ?? true)) return true;

  if (now - bundle.builtAt <= UNPROBED_TTL_MS && bundle.builtAt - now <= UNPROBED_TTL_MS) return true;

  if (!probe || probe.at === undefined || probe.at <= bundle.builtAt || probe.headSha === undefined || probe.updatedAt === undefined) return false;

  return probe.headSha === bundle.headSha && probe.updatedAt === bundle.updatedAt && (probe.checks === undefined || probe.checks === bundle.checks) && (probe.mergeStateStatus === undefined || probe.mergeStateStatus === bundle.mergeStateStatus);
}

/** Whether a parsed file has the shape of a bundle of this version. Only the store writes it, so the top level is what is checked. */
export const isPrContext = (v: unknown): v is PrContext => isJsonObject(v) && v.v === CONTEXT_VERSION && isJsonString(v.slug) && Array.isArray(v.threads) && Array.isArray(v.failing) && Array.isArray(v.rows) && Array.isArray(v.requested) && isJsonObject(v.conflict);

/** A stored bundle, or undefined for a file that does not have this shape (another version, hand-edited). */
export function readBundle(text: string): PrContext | undefined {
  try {
    const v = parseJson(text);

    return isPrContext(v) ? v : undefined;
  } catch {
    return undefined;
  }
}

export interface RenderOptions {
  /** Everything: whole comment bodies, hunks and log tails. */
  full: boolean;
  ageMs: number;
  /** Why the bundle may be older than it looks (a rate-limit pause, a failed read). */
  note?: string;
}

const BODY_CUT = 600;
const HUNK_LINES = 8;
const TAIL_LINES = 40;

const cut = (s: string, n: number): string => (s.length <= n ? s : s.slice(0, n) + "… (" + (s.length - n) + " more characters; --full)");

/** A bundle as the JSON `pr context --json` prints: compact unless `full`. */
export function viewOf(b: PrContext, o: RenderOptions): JsonValue {
  const comment = (c: ContextComment) => ({ author: c.author, bot: c.bot, body: o.full ? c.body : cut(c.body, BODY_CUT) });

  const view: JsonObject = {
    pr: b.slug + "#" + b.pr,
    title: b.title,
    state: b.state,
    url: b.url,
    head: b.headSha,
    base: b.baseRef,
    mergeStateStatus: b.mergeStateStatus,
    checks: b.checks,
    ageSeconds: Math.round(o.ageMs / 1000),
    threads: b.threads.map((t) => ({
      id: t.id,
      path: t.path,
      line: t.line ?? null,
      outdated: t.outdated,
      bot: t.bot,
      hunk: o.full ? t.hunk : t.hunk.split("\n").slice(-HUNK_LINES).join("\n"),
      comments: t.comments.map(comment),
    })),
    reviews: b.reviews.map((r) => ({ author: r.author, bot: r.bot, state: r.state, body: o.full ? r.body : cut(r.body, BODY_CUT) })),
    requested: b.requested.map((r) => r.login),
    failing: b.failing.map((f) => ({ name: f.name, state: f.state, link: f.link, logTail: f.logTail === undefined ? null : o.full ? f.logTail : f.logTail.split("\n").slice(-TAIL_LINES).join("\n"), logError: f.logError ?? null })),
    conflict: { ...b.conflict },
    truncated: b.truncated,
  };

  if (o.note) view.note = o.note;

  return view;
}

/** The text `pr context` prints: a header, then what needs doing. */
export function renderContext(b: PrContext, o: RenderOptions): string {
  const age = o.ageMs < 90_000 ? Math.round(o.ageMs / 1000) + "s" : Math.round(o.ageMs / 60_000) + "m";
  const lines = [b.slug + "#" + b.pr + " " + b.title, b.url, "state " + b.state + "  merge " + b.mergeStateStatus + "  checks " + b.checks + "  head " + b.headSha.slice(0, 8) + "  read " + age + " ago" + (o.note ? "  (" + o.note + ")" : "")];
  const c = b.conflict;

  lines.push(
    c.known
      ? "behind " + c.behind + ", ahead " + c.ahead + (c.conflicts ? ", CONFLICTS in " + (c.files ?? []).join(", ") : ", merges cleanly")
      : "conflicts not measured" + (c.reason ? ": " + c.reason : ""),
  );

  lines.push("", "unresolved threads: " + b.threads.length);

  for (const t of b.threads) {
    lines.push("- " + t.id + " " + t.path + (t.line === undefined ? "" : ":" + t.line) + (t.outdated ? " (outdated)" : "") + (t.bot ? " [bot]" : ""));

    for (const comment of t.comments) lines.push("    " + comment.author + (comment.bot ? " [bot]" : "") + ": " + (o.full ? comment.body : cut(comment.body, BODY_CUT)).replace(/\n/g, "\n      "));
  }

  if (b.reviews.length > 0) lines.push("", "reviews:");

  for (const r of b.reviews) lines.push("- " + r.author + " " + r.state + (r.body ? ": " + (o.full ? r.body : cut(r.body, BODY_CUT)).replace(/\n/g, "\n    ") : ""));

  lines.push("", "failing checks: " + b.failing.length);

  for (const f of b.failing) {
    lines.push("- " + f.name + " (" + f.state + ") " + f.link);

    if (f.logTail !== undefined) lines.push(...(o.full ? f.logTail : f.logTail.split("\n").slice(-TAIL_LINES).join("\n")).split("\n").map((l) => "    " + l));
    else if (f.logError) lines.push("    log unavailable: " + f.logError);
  }

  if (b.truncated.length > 0) lines.push("", "cut short by GitHub's page size: " + b.truncated.join(", "));

  return lines.join("\n") + "\n";
}

/** The file name of a bundle under `<meta>/pr-context`. */
export const bundleFile = (slug: string, pr: number): string => slug.replace("/", "-") + "-" + pr + ".json";

