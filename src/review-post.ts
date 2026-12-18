import { CleanupCause } from "./cleanup-log";
import { currentWorkspace } from "./paths";
import { beginRemoval, Landing } from "./remove";
import { commentBody, type Held, keptFindings, readHeld, reviewKey } from "./review-held";
import { readState, ReviewStatus, withState } from "./state";
import { fail } from "./util";

/**
 * Sending held feedback to GitHub. Only the user reaches this: the guard blocks an agent from `overbridge review post|approve|dismiss`.
 * `gh` is injected, so tests post nothing.
 */

export const ReviewEvent = { Comment: "COMMENT", RequestChanges: "REQUEST_CHANGES", Approve: "APPROVE" } as const;

export type ReviewEvent = (typeof ReviewEvent)[keyof typeof ReviewEvent];

export interface ReviewPayload {
  commit_id: string;
  body: string;
  event: ReviewEvent;
  comments: { path: string; line: number; side: "RIGHT"; body: string }[];
}

interface GhResult {
  ok: boolean;
  stdout: string;
  stderr: string;
}

export type Gh = (args: string[], input?: string) => GhResult;

const inline = (held: Held, withComments: boolean) => (withComments ? keptFindings(held) : []);

/** The review as GitHub takes it: each kept finding a line comment on the head commit. */
export function buildPayload(held: Held, event: ReviewEvent, withComments: boolean): ReviewPayload {
  return {
    commit_id: held.head,
    body: held.summary,
    event,
    comments: inline(held, withComments).map((f) => ({ path: f.file, line: f.line, side: "RIGHT", body: commentBody(f) })),
  };
}

/** The same review with every comment folded into the body: what is sent when GitHub rejects a line that is not in the diff. */
export function foldedPayload(held: Held, event: ReviewEvent, withComments: boolean): ReviewPayload {
  const list = inline(held, withComments).map((f) => `- \`${f.file}:${f.line}\` ${commentBody(f).replaceAll("\n\n", "\n  ")}`);

  return { commit_id: held.head, body: [held.summary, ...list].filter(Boolean).join("\n\n"), event, comments: [] };
}

export interface PostOptions {
  event: ReviewEvent;
  /** Send the kept findings as comments. An approval sends only the summary unless this is set. */
  withComments: boolean;
  dryRun: boolean;
  /** Send even when the PR head is not the commit the feedback was prepared for. */
  force: boolean;
  /** The feedback the user confirmed: refuse when the held file no longer matches it, so a re-hold is never sent unseen. */
  confirmed?: Held;
}

export interface PostResult {
  message: string;
  payload: ReviewPayload;
  sent: boolean;
}

/** What `gh` says is the PR's current head commit. */
function currentHead(gh: Gh, slug: string, pr: number): string {
  const r = gh(["pr", "view", String(pr), "-R", slug, "--json", "headRefOid", "-q", ".headRefOid"]);

  if (!r.ok) fail(`could not read ${slug}#${pr}: ${r.stderr.trim()}`);

  return r.stdout.trim();
}

/** Whether GitHub's reply says it refused a line comment, not the whole review. */
const lineCommentRefused = (reply: string): boolean => /HTTP 422|Unprocessable/i.test(reply) && /line|position|path|diff/i.test(reply);

/** Refuses (by failing) a send that would repeat a posted review, go out unseen, or go to a PR that has moved on. */
function assertSendable(ws: string, opts: PostOptions, review: { status?: string }, held: Held, gh: Gh): void {
  if (opts.confirmed && JSON.stringify(opts.confirmed) !== JSON.stringify(held)) {
    fail("the feedback changed after you opened it; open it again to see what would be sent");
  }

  if ((review.status === ReviewStatus.Posted || review.status === ReviewStatus.Approved) && !opts.force) {
    fail(`${ws} was already ${review.status}; check the PR before sending again, or pass --force`);
  }

  const head = currentHead(gh, held.slug, held.pr);

  if (head !== held.head && !opts.force) {
    fail(`${held.slug}#${held.pr} has new commits since the feedback was prepared (${held.head.slice(0, 8)} -> ${head.slice(0, 8)}); wait for the refresh or pass --force`);
  }
}

/** Post (or approve) `ws`'s held review. Falls back to one body comment when GitHub refuses a line comment. */
export function postHeld(ws: string, opts: PostOptions, gh: Gh): PostResult {
  const review = readState().workspaces[ws]?.review;
  const held = readHeld(ws);

  if (!review) fail(`${ws} is not a review environment`);

  if (!held) fail(`nothing is held for ${ws}: the review has not been prepared yet`);

  assertSendable(ws, opts, review, held, gh);

  const payload = buildPayload(held, opts.event, opts.withComments);

  if (opts.dryRun) {
    return { message: `would post to ${held.slug}#${held.pr}`, payload, sent: false };
  }

  const url = `repos/${held.slug}/pulls/${held.pr}/reviews`;
  let sent = gh(["api", "-X", "POST", url, "--input", "-"], JSON.stringify(payload));
  let used = payload;

  if (!sent.ok && payload.comments.length && lineCommentRefused(sent.stderr + sent.stdout)) {
    used = foldedPayload(held, opts.event, opts.withComments);
    sent = gh(["api", "-X", "POST", url, "--input", "-"], JSON.stringify(used));
  }

  if (!sent.ok) fail(`the review may not have been sent (${(sent.stderr || sent.stdout).trim() || "no reply from gh"}); check the PR before trying again`);

  withState((s) => {
    const w = s.workspaces[ws];

    if (w?.review) w.review = { ...w.review, status: opts.event === ReviewEvent.Approve ? ReviewStatus.Approved : ReviewStatus.Posted };
  });

  const how = used.comments.length ? `${used.comments.length} comment(s)` : used === payload ? "the summary" : "everything folded into the summary";

  return { message: `posted ${opts.event} to ${held.slug}#${held.pr} with ${how}`, payload: used, sent: true };
}

/** Dismiss the review request in `ws`: never open an environment for it again, and remove this one. Returns a refusal, if any. */
export function dismissReview(ws: string): string | undefined {
  const review = readState().workspaces[ws]?.review;

  if (!review) return `${ws} is not a review environment`;

  const refusal = beginRemoval(ws, { landing: Landing.IfFocused, cause: CleanupCause.Cleanup });

  // only a removal that is under way stops the request coming back
  if (!refusal) {
    withState((s) => {
      s.reviewDismissed = [...new Set([...(s.reviewDismissed ?? []), reviewKey(review.slug, review.pr)])];
    });
  }

  return refusal;
}

/** The review environment a command acts on: `--ws`, else the workspace it runs in. */
export function reviewTarget(ws: string | undefined): string {
  const name = ws ?? currentWorkspace();

  if (!name || !readState().workspaces[name]?.review) fail("name a review environment with --ws <name>");

  return name;
}

/** A hung network must not freeze the pane that posts. */
const GH_TIMEOUT_MS = 30_000;

/** The real `gh`. */
export const realGh: Gh = (args, input) => {
  const r = Bun.spawnSync({ cmd: ["gh", ...args], stdin: input === undefined ? "ignore" : new TextEncoder().encode(input), stdout: "pipe", stderr: "pipe", timeout: GH_TIMEOUT_MS });

  return { ok: r.exitCode === 0, stdout: r.stdout.toString(), stderr: r.stderr.toString() };
};
