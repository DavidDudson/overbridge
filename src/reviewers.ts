import type { Decision } from "./pr-look";
import { ICON } from "./icons";

/**
 * What the automated reviewers (Copilot, CodeRabbit) have done on a PR, read from `gh pr view` JSON.
 * Pass/fail/running is not enough for these: a reviewer out of quota never starts, and that looks
 * different from a review that has not landed yet.
 */

const REVIEWER_STATES = ["reviewing", "reviewed", "changes", "comments", "limited", "skipped", "failed", "none"] as const;

export type ReviewerState = (typeof REVIEWER_STATES)[number];

export interface ReviewerStatus {
  name: "Copilot" | "CodeRabbit";
  state: ReviewerState;
  /** Short extra text, e.g. how long until a rate-limited reviewer is back: `56m`. */
  detail?: string;
  /** Where clicking should go; the PR when the reviewer has no page of its own. */
  url?: string;
}

/** The slice of `gh pr view --json reviewRequests,latestReviews,comments,statusCheckRollup` read here. */
export interface ReviewerView {
  reviewRequests?: { login?: string; name?: string }[];
  latestReviews?: { author?: { login?: string; type?: string }; state?: string; submittedAt?: string; url?: string }[];
  comments?: { author?: { login?: string; type?: string }; body?: string; createdAt?: string; url?: string }[];
  statusCheckRollup?: { name?: string; context?: string; status?: string; conclusion?: string; state?: string; detailsUrl?: string; targetUrl?: string; startedAt?: string; completedAt?: string }[];
  /** Unresolved review threads each reviewer opened, from `threadsCommand`. */
  unresolved?: Partial<Record<"Copilot" | "CodeRabbit", number>>;
  /** Unresolved review threads opened by people, not bots. */
  humanUnresolved?: number;
  /** Unresolved review threads opened by bots; read from the batch reply, which has every thread's author. */
  botUnresolved?: number;
  reviewDecision?: Decision;
}

const COPILOT = /copilot/i;
const CODERABBIT = /coderabbit/i;
const RATE_LIMITED = "rate limited by coderabbit.ai";
const FAILURE_MARKER = "failure by coderabbit.ai";
const PAUSED_WORDS = ["review paused", "reviews paused"];

/** How long a started CodeRabbit check stays pending before it reads as absent: it is advisory, so nothing waits past this. */
export const DEFAULT_RABBIT_PENDING_MS = 300_000;

/** `56 minutes` to `56m`, `1 hour 2 minutes` to `1h 2m`. */
export const shortDuration = (text: string): string =>
  text
    .replace(/(\d+)\s*days?/gi, "$1d")
    .replace(/(\d+)\s*hours?/gi, "$1h")
    .replace(/(\d+)\s*minutes?/gi, "$1m")
    .replace(/(\d+)\s*seconds?/gi, "$1s")
    .replace(/\s+and\s+/gi, " ")
    .trim();

/**
 * Copilot has no check of its own, so its state is its review: landed (reviewed or changes requested),
 * requested and pending (reviewing), or neither. Neither is what a PR looks like when the request was
 * never made, the repo has no Copilot review, or the account is out of premium requests: GitHub accepts
 * the request and silently does nothing, so these cannot be told apart.
 */
function copilot(view: ReviewerView, pr: string): ReviewerStatus {
  const review = view.latestReviews?.find((r) => COPILOT.test(r.author?.login ?? ""));

  if (review) return { name: "Copilot", state: review.state === "CHANGES_REQUESTED" ? "changes" : "reviewed", url: review.url ?? pr };

  if (view.reviewRequests?.some((r) => COPILOT.test(`${r.login ?? ""} ${r.name ?? ""}`))) return { name: "Copilot", state: "reviewing", url: pr };

  return { name: "Copilot", state: "none", url: pr };
}

/**
 * CodeRabbit reports through a check and a summary comment. A comment carrying its rate-limit marker
 * newer than its last review means it is out of quota (the comment says when it is back); otherwise the
 * check says whether it is running, skipped (draft, ignored branch) or done.
 */
function codeRabbit(view: ReviewerView, pr: string, now: number): ReviewerStatus {
  const review = view.latestReviews?.find((r) => CODERABBIT.test(r.author?.login ?? ""));
  const notices = (view.comments ?? []).filter((c) => CODERABBIT.test(c.author?.login ?? ""));
  const noticeWith = (needle: string) => notices.filter((c) => (c.body ?? "").toLowerCase().includes(needle)).at(-1);
  const limit = noticeWith(RATE_LIMITED);

  if (limit && newerThan(limit.createdAt, review?.submittedAt)) return rateLimited(limit, pr);

  const check = view.statusCheckRollup?.find((c) => CODERABBIT.test(c.name ?? c.context ?? ""));

  if (review) return { name: "CodeRabbit", state: review.state === "CHANGES_REQUESTED" ? "changes" : "reviewed", url: review.url ?? checkUrl(check, pr) };

  if (noticeWith(FAILURE_MARKER)) return { name: "CodeRabbit", state: "failed", url: checkUrl(check, pr) };

  if (PAUSED_WORDS.some((words) => noticeWith(words))) return { name: "CodeRabbit", state: "skipped", detail: "paused", url: checkUrl(check, pr) };

  return rabbitCheck(check, pr, now);
}

/** CodeRabbit's state from its check alone; a check still running past the window is treated as absent, not waited for. */
function rabbitCheck(check: ReviewerCheck | undefined, pr: string, now: number): ReviewerStatus {
  if (!check) return { name: "CodeRabbit", state: "none", url: pr };

  const state = checkState(check.conclusion || check.state || check.status || "");
  const started = Date.parse(check.startedAt ?? "");

  if (state === "reviewing" && Number.isFinite(started) && now - started > DEFAULT_RABBIT_PENDING_MS) return { name: "CodeRabbit", state: "none", url: pr };

  return { name: "CodeRabbit", state, url: checkUrl(check, pr) };
}

/** Whether a comment is newer than the last review; any comment is newer than no review. */
const newerThan = (createdAt: string | undefined, submittedAt: string | undefined): boolean => !submittedAt || (createdAt ?? "") > submittedAt;

type ReviewerCheck = NonNullable<ReviewerView["statusCheckRollup"]>[number];

const checkUrl = (check: ReviewerCheck | undefined, pr: string): string => check?.detailsUrl ?? check?.targetUrl ?? pr;

type ReviewerComment = NonNullable<ReviewerView["comments"]>[number];

/** CodeRabbit is out of quota; the comment says when it is back. */
function rateLimited(limit: ReviewerComment, pr: string): ReviewerStatus {
  const wait = /available in\s+([^*\n.]+?)\.?\s*\*\*/i.exec(limit.body ?? "")?.[1];

  const limited: ReviewerStatus = { name: "CodeRabbit", state: "limited", url: limit.url ?? pr };

  if (wait) limited.detail = shortDuration(wait);

  return limited;
}

/** What a CodeRabbit check outcome means for the reviewer's state. */
function checkState(outcome: string): ReviewerState {
  if (["SUCCESS", "PASSED"].includes(outcome)) return "reviewed";

  if (["NEUTRAL", "SKIPPED"].includes(outcome)) return "skipped";

  if (["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED"].includes(outcome)) return "failed";

  return "reviewing";
}

/** Both reviewers' statuses for a PR at `pr` (its URL). CodeRabbit is left out when the repo never uses it. */
export function reviewerStatuses(view: ReviewerView, pr: string, now: number = Date.now()): ReviewerStatus[] {
  const rabbit = codeRabbit(view, pr, now);

  // unresolved threads beat every other state: they are what needs doing next
  const flag = (r: ReviewerStatus): ReviewerStatus => {
    const n = view.unresolved?.[r.name] ?? 0;

    return n > 0 ? { ...r, state: "comments", detail: String(n) } : r;
  };

  return [flag(copilot(view, pr)), ...(rabbit.state === "none" ? [] : [flag(rabbit)])];
}

export const REVIEWER_LOOK: Record<ReviewerState, { icon: string; color: "green" | "yellow" | "red" | "blue" | "grey" | "cyan" }> = {
  reviewing: { icon: ICON.Pending, color: "yellow" },
  reviewed: { icon: ICON.Ok, color: "green" },
  changes: { icon: ICON.Alert, color: "red" },
  comments: { icon: ICON.Comments, color: "blue" },
  limited: { icon: ICON.Limited, color: "yellow" },
  skipped: { icon: ICON.Unknown, color: "grey" },
  failed: { icon: ICON.Alert, color: "red" },
  none: { icon: ICON.Unknown, color: "grey" },
};

/** The button text: `󰗠 Copilot`, `󰜺 CodeRabbit 56m`. */
export const reviewerLabel = (r: ReviewerStatus) => `${REVIEWER_LOOK[r.state].icon} ${r.name}${r.detail ? ` ${r.detail}` : ""}`;

/** The first comment's author on each review thread, and whether the thread is resolved: what the unresolved count reads. */
const THREADS_QUERY = "query($owner:String!,$repo:String!,$number:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$number){reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved comments(first:1){nodes{author{__typename login}}}}}}}}";

/** The `gh api graphql` command listing a PR's review threads, or undefined when `url` is not a GitHub PR URL. */
export function threadsCommand(url: string): string[] | undefined {
  const m = /github\.com\/([^/]+)\/([^/]+)\/pull\/(\d+)/.exec(url);

  if (!m) return undefined;

  return ["gh", "api", "graphql", "-f", `query=${THREADS_QUERY}`, "-F", `owner=${m[1]}`, "-F", `repo=${m[2]}`, "-F", `number=${m[3]}`];
}

type ThreadNodes = { isResolved?: boolean; comments?: { nodes?: { author?: { login?: string; __typename?: string } }[] } }[];

/** Unresolved review threads per reviewer, from a PR's thread nodes. A thread belongs to whoever opened it. */
export function countUnresolved(threads: ThreadNodes): NonNullable<ReviewerView["unresolved"]> {
  const counts: NonNullable<ReviewerView["unresolved"]> = {};

  for (const t of threads) {
    if (t.isResolved) continue;
    const login = t.comments?.nodes?.[0]?.author?.login ?? "";
    const name = COPILOT.test(login) ? "Copilot" : CODERABBIT.test(login) ? "CodeRabbit" : undefined;

    if (name) counts[name] = (counts[name] ?? 0) + 1;
  }

  return counts;
}

/** Logins of bots that open review threads besides Copilot and CodeRabbit. */
const OTHER_BOT = /\[bot\]$|-bot$|^github-actions$/i;

/** Whether a thread author is an automated reviewer, by GitHub's account type or by login. */
const isBotAuthor = (author: { login?: string; __typename?: string } | undefined): boolean => {
  const login = author?.login ?? "";

  return login !== "" && (author?.__typename === "Bot" || COPILOT.test(login) || CODERABBIT.test(login) || OTHER_BOT.test(login));
};

/** Unresolved review threads opened by a person: not Copilot, CodeRabbit or another bot, by GitHub's account type or by login. */
const countHumanUnresolved = (threads: ThreadNodes): number =>
  threads.filter((t) => {
    const author = t.comments?.nodes?.[0]?.author;

    return !t.isResolved && (author?.login ?? "") !== "" && !isBotAuthor(author);
  }).length;

/** Unresolved review threads opened by an automated reviewer (Copilot, CodeRabbit or any other bot): the ones the watch sends an agent to resolve. */
export const countBotUnresolved = (threads: ThreadNodes): number =>
  threads.filter((t) => {
    return !t.isResolved && isBotAuthor(t.comments?.nodes?.[0]?.author);
  }).length;

/** Open threads per automated reviewer, and how many people opened. */
export interface ThreadCounts {
  unresolved: NonNullable<ReviewerView["unresolved"]>;
  human: number;
}

/** `ThreadCounts` from one list of thread nodes. */
export const threadCounts = (threads: ThreadNodes): ThreadCounts => ({
  unresolved: countUnresolved(threads),
  human: countHumanUnresolved(threads),
});

const threadNodes = (out: string | undefined): ThreadNodes => JSON.parse(out ?? "")?.data?.repository?.pullRequest?.reviewThreads?.nodes ?? [];

/** `threadCounts` from `threadsCommand`'s output; undefined when it cannot be read. A list cut short at 100 threads leaves `human` unknown, since the rest may hold people's threads. */
export function parseThreads(out: string | undefined): (Omit<ThreadCounts, "human"> & { human?: number }) | undefined {
  try {
    const counts = threadCounts(threadNodes(out));
    const more = JSON.parse(out ?? "")?.data?.repository?.pullRequest?.reviewThreads?.pageInfo?.hasNextPage === true;

    return more ? { unresolved: counts.unresolved } : counts;
  } catch {
    return undefined;
  }
}

/** Unresolved review threads per reviewer, from `threadsCommand`'s output. */
export function parseUnresolved(out: string | undefined): NonNullable<ReviewerView["unresolved"]> {
  try {
    return countUnresolved(threadNodes(out));
  } catch {
    // no output or not JSON: no counts
    return {};
  }
}
