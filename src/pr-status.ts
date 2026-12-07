import { classify, FailClass, RERUN_BUDGET } from "./ci-checks";
import { CheckBucket } from "./pr-checks";
import type { ContextThread, PrContext } from "./pr-context";

/**
 * `overbridge pr status`: the decision-ready view of a PR's context bundle. Pure: the bundle and a few local facts in, one compact
 * object out, with the one next step to take. It reads what `pr context` holds, so it costs no GitHub call of its own.
 */

/** Lines of a failing check's log kept: `pr context` has the rest. */
export const STATUS_TAIL_LINES = 12;

const FIRST_LINE_CUT = 140;

export const WatchState = { Watching: "watching", Paused: "paused", None: "none" } as const;

export type WatchState = (typeof WatchState)[keyof typeof WatchState];

export interface StatusFacts {
  /** The repo name `overbridge` commands take. */
  repo: string;
  /** Checks that gate a merge (`ci.gates`), or none. */
  gates?: RegExp | undefined;
  /** Reruns spent on a check for this commit. */
  rerunsSpent: (name: string) => number;
  watch: WatchState;
  /** This worktree's HEAD, when its branch is the PR's claimed one. */
  localHead?: string | undefined;
  /** The read was asked to go to GitHub (`--fresh`): a refresh cannot improve it. */
  fresh: boolean;
  ageMs: number;
  /** Why the bundle may be older than it looks. */
  note?: string | undefined;
}

export interface StatusThread {
  id: string;
  path: string;
  line: number | null;
  outdated: boolean;
  first: string;
}

export const NextAction = { None: "none", MergeMain: "merge-main", Push: "push", Rerun: "rerun", FixCi: "fix-ci", ResolveFeedback: "resolve-feedback", AddressReview: "address-review", Refresh: "refresh", Verify: "verify", Wait: "wait", Ready: "ready" } as const;

export type NextAction = (typeof NextAction)[keyof typeof NextAction];

export interface StatusNext {
  action: NextAction;
  /** The exact command or skill to run; empty when there is nothing to do. */
  command: string;
  why: string;
}

export interface PrStatus {
  pr: string;
  title: string;
  url: string;
  state: string;
  head: string;
  mergeStateStatus: string;
  base: { ref: string; known: boolean; behind: number | null; ahead: number | null; conflicts: boolean | null; files: string[] };
  /** Whether this worktree's HEAD is the PR's head; null when this worktree does not hold the PR's branch. */
  pushed: boolean | null;
  checks: {
    rollup: string;
    failed: { name: string; class: FailClass; link: string; logTail: string | null; rerunsLeft: number }[];
    gates: { name: string; bucket: CheckBucket }[];
    pending: string[];
    passed: number;
  };
  threads: { bot: StatusThread[]; human: StatusThread[] };
  reviews: { inFlight: string[]; latest: { author: string; bot: boolean; state: string }[] };
  watch: WatchState;
  ageSeconds: number;
  next: StatusNext;
  truncated: string[];
  note?: string;
}

const firstLine = (s: string): string => {
  const line = s.split("\n").find((l) => l.trim() !== "") ?? "";

  return line.length <= FIRST_LINE_CUT ? line : line.slice(0, FIRST_LINE_CUT) + "…";
};

const threadOf = (t: ContextThread): StatusThread => ({ id: t.id, path: t.path, line: t.line ?? null, outdated: t.outdated, first: firstLine(t.comments[0]?.body ?? "") });

/** The newest review of each author, in the order they were given; a later comment-only review does not replace an approval or a request for changes. */
function latestReviews(b: PrContext): PrStatus["reviews"]["latest"] {
  const last = new Map<string, PrContext["reviews"][number]>();

  for (const r of b.reviews) {
    const held = last.get(r.author);

    if (r.state === "COMMENTED" && held !== undefined && held.state !== "COMMENTED") continue;

    last.delete(r.author);
    last.set(r.author, r);
  }

  return [...last.values()].map((r) => ({ author: r.author, bot: r.bot, state: r.state }));
}

const contextCommand = (b: PrContext, f: StatusFacts): string => "overbridge pr context " + f.repo + " --pr " + b.pr;

/** `s` as one shell word: a check name is set by whoever can add a check to the PR, so it is never put in a command bare or double-quoted. */
export const shellWord = (s: string): string => "'" + s.replaceAll("'", "'\\''") + "'";

/** The one step to take, from the first rule that matches. Order matters: what blocks the rest comes first. */
export function nextOf(s: Omit<PrStatus, "next">, b: PrContext, f: StatusFacts): StatusNext {
  const done = (action: NextAction, why: string, command = ""): StatusNext => ({ action, command, why });

  if (s.state !== "OPEN") return done(NextAction.None, "the PR is " + s.state.toLowerCase());

  // DIRTY is GitHub's own word for a conflict, so it counts when the server could not measure one
  if (s.base.conflicts === true || s.mergeStateStatus === "DIRTY") return done(NextAction.MergeMain, s.base.files.length > 0 ? "the base conflicts in " + s.base.files.join(", ") : "GitHub reports a conflict with " + s.base.ref, "/merge-main");

  // behind alone is not a step: only a repo that requires an up-to-date branch reports BEHIND
  if (s.mergeStateStatus === "BEHIND") return done(NextAction.MergeMain, "the branch is behind " + s.base.ref + (s.base.behind ? " by " + s.base.behind : "") + " and the repo requires it up to date", "/merge-main");

  if (s.pushed === false) return done(NextAction.Push, "this worktree's HEAD is not the PR's head", "git push");

  const infra = s.checks.failed.find((c) => c.class === FailClass.Infra && c.rerunsLeft > 0);

  if (infra) return done(NextAction.Rerun, infra.name + " failed on infrastructure; " + infra.rerunsLeft + " rerun(s) left", "overbridge ci rerun " + f.repo + " --pr " + b.pr + " --check " + shellWord(infra.name));

  const failed = s.checks.failed[0];

  if (failed) return done(NextAction.FixCi, failed.name + " failed (" + failed.class + "); " + s.checks.failed.length + " failing", "overbridge ci logs " + f.repo + " --pr " + b.pr + " --failed");

  if (s.threads.bot.length > 0) return done(NextAction.ResolveFeedback, s.threads.bot.length + " unresolved bot thread(s)", "/resolve-feedback");

  if (s.threads.human.length > 0) return done(NextAction.AddressReview, s.threads.human.length + " unresolved human thread(s): fix the code, leave the threads to the reviewer", contextCommand(b, f));

  const changes = s.reviews.latest.find((r) => !r.bot && r.state === "CHANGES_REQUESTED");

  if (changes) return done(NextAction.AddressReview, changes.author + " requested changes", contextCommand(b, f));

  const gating = s.checks.gates.filter((g) => g.bucket === CheckBucket.Pending).map((g) => g.name);

  const waiting = [
    s.checks.pending.length > 0 ? s.checks.pending.length + " check(s) pending" : "",
    gating.length > 0 ? "gate(s) pending: " + gating.join(", ") : "",
    s.reviews.inFlight.length > 0 ? "review in flight from " + s.reviews.inFlight.join(", ") : "",
    s.mergeStateStatus === "UNKNOWN" ? "GitHub has not computed the merge state" : "",
  ].filter(Boolean);

  if (waiting.length > 0) return done(NextAction.Wait, waiting.join("; "));

  // an answer built on a cut-short or stale read must not read as "ready": one fresh read when that can help, then the facts to check by hand
  const stale = f.note?.startsWith("stale") === true;

  if (stale && !f.fresh) return done(NextAction.Refresh, "the bundle is stale", "overbridge pr status " + f.repo + " --pr " + b.pr + " --fresh");

  if (s.truncated.length > 0 || stale) return done(NextAction.Verify, (s.truncated.length > 0 ? "GitHub's reply was cut short (" + s.truncated.join(", ") + ")" : "GitHub could not be read again (" + f.note + ")") + ", so nothing can be called ready: check the rest by hand", contextCommand(b, f));

  if (s.mergeStateStatus === "BLOCKED") return done(NextAction.Wait, "checks pass and no thread is open; the PR is blocked on an approval or a rule");

  return done(NextAction.Ready, "nothing is outstanding");
}

/** The status of `b`. */
export function statusOf(b: PrContext, f: StatusFacts): PrStatus {
  const c = b.conflict;
  const isGate = (name: string) => f.gates?.test(name) === true;
  const failedRows = b.rows.filter((r) => r.bucket === CheckBucket.Fail || r.bucket === CheckBucket.Cancel);

  const failed = failedRows.map((r) => {
    const kept = b.failing.find((x) => x.link === r.link && x.name === r.name);
    const tail = kept?.logTail;

    return {
      name: r.name,
      class: classify({ name: r.name, state: kept?.state ?? "", bucket: r.bucket, link: r.link }, tail ?? ""),
      link: r.link,
      logTail: tail === undefined ? null : tail.split("\n").slice(-STATUS_TAIL_LINES).join("\n"),
      rerunsLeft: Math.max(0, RERUN_BUDGET - f.rerunsSpent(r.name)),
    };
  });

  const partial: Omit<PrStatus, "next"> = {
    pr: b.slug + "#" + b.pr,
    title: b.title,
    url: b.url,
    state: b.state,
    head: b.headSha,
    mergeStateStatus: b.mergeStateStatus,
    base: { ref: b.baseRef, known: c.known, behind: c.behind ?? null, ahead: c.ahead ?? null, conflicts: c.conflicts ?? null, files: c.files ?? [] },
    pushed: f.localHead === undefined ? null : f.localHead === b.headSha,
    checks: {
      rollup: b.checks,
      failed,
      gates: b.rows.filter((r) => isGate(r.name)).map((r) => ({ name: r.name, bucket: r.bucket })),
      pending: b.rows.filter((r) => r.bucket === CheckBucket.Pending && !isGate(r.name)).map((r) => r.name),
      passed: b.rows.filter((r) => r.bucket === CheckBucket.Pass).length,
    },
    threads: { bot: b.threads.filter((t) => t.bot).map(threadOf), human: b.threads.filter((t) => !t.bot).map(threadOf) },
    reviews: { inFlight: b.requested.map((r) => r.login), latest: latestReviews(b) },
    watch: f.watch,
    ageSeconds: Math.round(f.ageMs / 1000),
    truncated: b.truncated,
  };

  const status: PrStatus = { ...partial, next: nextOf(partial, b, f) };

  if (f.note) status.note = f.note;

  return status;
}

/** What a failed run prints, the shape every deterministic step uses: the step that failed, what is done, the exact next command. */
export interface StatusFailure {
  ok: false;
  step: string;
  error: string;
  done: string[];
  next: string;
}

export const failureOf = (step: string, error: string, next: string, done: string[] = []): StatusFailure => ({ ok: false, step, error, done, next });
