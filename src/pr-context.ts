import { isOlder } from "./stamp";
import { isJsonObject, isJsonString, type JsonObject, type JsonValue, objectField, parseJson, stringField } from "./json";
import { CheckBucket, newestPerName, rowOf } from "./pr-checks";
import { runIds } from "./ci-checks";

/**
 * The PR context bundle: everything an agent rebuilds by hand when it picks a PR up (unresolved review threads with their text and
 * diff hunk, review summaries, failing checks with a log tail, conflict facts), read once and kept on the server so a later read
 * costs no GitHub call. Pure: the query, its parser, the conflict reader (over an injected git), the freshness rule and the render.
 * `pr-context-store.ts` keeps it and `pr-context-run.ts` is the client; `pr-status.ts` (`pr status`) reads the same `PrContext`.
 */

export const CONTEXT_VERSION = 2;

interface ContextComment {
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
interface ContextCheck {
  name: string;
  bucket: CheckBucket;
  link: string;
}

/** A reviewer a review is still asked of (a Copilot or CodeRabbit run in flight shows here). */
interface ContextReviewer {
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

const nodesOf = (v: JsonValue | undefined): JsonObject[] => {
  const list = isJsonObject(v) && Array.isArray(v.nodes) ? v.nodes : [];

  return list.filter(isJsonObject);
};

const hasMore = (v: JsonValue | undefined, flag: "hasNextPage" | "hasPreviousPage"): boolean => (isJsonObject(v) ? objectField(v, "pageInfo")?.[flag] === true : false);

/** The check contexts of the last commit, as the rows `pr checks` shows (newest run per name). */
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

/** What the query reads, before the log tails and the conflict facts (which need more than GitHub's reply) are added. */
export type RawContext = Omit<PrContext, "failing" | "conflict" | "builtAt" | "key" | "rows"> & { rows: ReturnType<typeof checkRows> };

/** The newest time among the threads', comments' and reviews' own stamps: moves on any reply, edit or review. */
const newest = (stamps: readonly string[]): string => stamps.reduce((a, b) => (a > b ? a : b), "");

/** The cache key: head sha, then the newest thread, comment and review time. */
export const contextKeyOf = (headSha: string, threads: readonly ContextThread[], reviews: readonly ContextReview[]): string =>
  headSha + ":" + newest([...threads.flatMap((t) => t.comments.map((c) => c.updatedAt)), ...reviews.map((r) => r.submittedAt)]);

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

  if (!isOlder(bundle.builtAt, now, UNPROBED_TTL_MS)) return true;

  return probeAgrees(bundle, probe);
}

/** Whether a store that looked at the PR after the bundle was read still sees the bundle's head, update time and check state. */
function probeAgrees(bundle: PrContext, probe: ContextProbe | undefined): boolean {
  if (!probe || probe.at === undefined || probe.at <= bundle.builtAt || probe.headSha === undefined || probe.updatedAt === undefined) return false;

  const same = (seen: string | undefined, held: string): boolean => seen === undefined || seen === held;

  return probe.headSha === bundle.headSha && probe.updatedAt === bundle.updatedAt && same(probe.checks, bundle.checks) && same(probe.mergeStateStatus, bundle.mergeStateStatus);
}

/** Whether a parsed file has the shape of a bundle of this version. Only the store writes it, so the top level is what is checked. */
const isPrContext = (v: unknown): v is PrContext => isJsonObject(v) && v.v === CONTEXT_VERSION && isJsonString(v.slug) && Array.isArray(v.threads) && Array.isArray(v.failing) && Array.isArray(v.rows) && Array.isArray(v.requested) && isJsonObject(v.conflict);

/** A stored bundle, or undefined for a file that does not have this shape (another version, hand-edited). */
export function readBundle(text: string): PrContext | undefined {
  try {
    const v = parseJson(text);

    return isPrContext(v) ? v : undefined;
  } catch {
    return undefined;
  }
}

/** The file name of a bundle under `<meta>/pr-context`. */
export const bundleFile = (slug: string, pr: number): string => slug.replace("/", "-") + "-" + pr + ".json";

