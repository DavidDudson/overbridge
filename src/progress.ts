import { commandGroup } from "./history";
import { Decision } from "./pr-look";
import type { Layer, Phase, PhaseRecord } from "./task-status";
import type { ReviewerStatus } from "./reviewers";
import type { Color } from "./term";
import type { PrInfo, PrStatus, TopCache, TopLink } from "./top";

/**
 * Where a workspace is in its lifecycle, as a row of cells: each gate (a check, a review, CI) is followed by the
 * fixes it asked for. Pure: the facts come from `src/progress-facts.ts` and the top cache.
 */

export const Stage = {
  Plan: "plan",
  Implement: "implement",
  Check: "check",
  CheckFix: "check-fix",
  Review: "mob-review",
  ReviewFix: "review-fix",
  Pr: "pr",
  Ci: "ci",
  CiFix: "ci-fix",
  AiReview: "ai-review",
  AiFix: "ai-fix",
  HumanReview: "human-review",
  HumanFix: "human-fix",
  SyncMain: "sync-main",
  Mergeable: "mergeable",
  Merged: "merged",
} as const;

export type Stage = (typeof Stage)[keyof typeof Stage];

/** Every stage, in lifecycle order. */
export const STAGES: readonly Stage[] = Object.values(Stage);

export const StageGroup = { Local: "local", Remote: "remote", People: "people", Land: "land" } as const;

export type StageGroup = (typeof StageGroup)[keyof typeof StageGroup];

export const GROUP_OF: Record<Stage, StageGroup> = {
  [Stage.Plan]: StageGroup.Local,
  [Stage.Implement]: StageGroup.Local,
  [Stage.Check]: StageGroup.Local,
  [Stage.CheckFix]: StageGroup.Local,
  [Stage.Review]: StageGroup.Local,
  [Stage.ReviewFix]: StageGroup.Local,
  [Stage.Pr]: StageGroup.Remote,
  [Stage.Ci]: StageGroup.Remote,
  [Stage.CiFix]: StageGroup.Remote,
  [Stage.AiReview]: StageGroup.People,
  [Stage.AiFix]: StageGroup.People,
  [Stage.HumanReview]: StageGroup.People,
  [Stage.HumanFix]: StageGroup.People,
  [Stage.SyncMain]: StageGroup.Land,
  [Stage.Mergeable]: StageGroup.Land,
  [Stage.Merged]: StageGroup.Land,
};

export const STAGE_LABEL: Record<Stage, string> = {
  [Stage.Plan]: "plan",
  [Stage.Implement]: "implement",
  [Stage.Check]: "local check",
  [Stage.CheckFix]: "check fixes",
  [Stage.Review]: "mob review",
  [Stage.ReviewFix]: "review fixes",
  [Stage.Pr]: "PR",
  [Stage.Ci]: "CI",
  [Stage.CiFix]: "CI fixes",
  [Stage.AiReview]: "AI review",
  [Stage.AiFix]: "AI fixes",
  [Stage.HumanReview]: "human review",
  [Stage.HumanFix]: "human fixes",
  [Stage.SyncMain]: "sync main",
  [Stage.Mergeable]: "mergeable",
  [Stage.Merged]: "merged",
};

/** The section and step the status line names for each stage: `check:fix`, `ai:review`. Fix cells share their gate's section. */
export const SECTION_STEP: Record<Stage, readonly [section: string, step: string]> = {
  [Stage.Plan]: ["plan", "design"],
  [Stage.Implement]: ["implement", "code"],
  [Stage.Check]: ["check", "run"],
  [Stage.CheckFix]: ["check", "fix"],
  [Stage.Review]: ["review", "panel"],
  [Stage.ReviewFix]: ["review", "fix"],
  [Stage.Pr]: ["pr", "open"],
  [Stage.Ci]: ["ci", "run"],
  [Stage.CiFix]: ["ci", "fix"],
  [Stage.AiReview]: ["ai", "review"],
  [Stage.AiFix]: ["ai", "fix"],
  [Stage.HumanReview]: ["human", "review"],
  [Stage.HumanFix]: ["human", "fix"],
  [Stage.SyncMain]: ["land", "sync"],
  [Stage.Mergeable]: ["land", "ready"],
  [Stage.Merged]: ["land", "merged"],
};

/** The section and step a card in this progress is at; a mergeable bar is at `land:ready`. */
export function sectionStep(p: Pick<Progress, "current" | "mergeable">) {
  const [section, step] = SECTION_STEP[p.mergeable ? Stage.Mergeable : p.current];

  return { section, step };
}

/** One cell's state. `Clean` is a fix cell whose gate found nothing; `Skipped` is a cell passed over on the way to a later one. */
export const Cell = {
  Pending: "pending",
  Running: "running",
  Failed: "failed",
  Done: "done",
  Clean: "clean",
  Skipped: "skipped",
  NotApplicable: "n/a",
} as const;

export type Cell = (typeof Cell)[keyof typeof Cell];

const SETTLED: ReadonlySet<Cell> = new Set<Cell>([Cell.Done, Cell.Clean, Cell.Skipped, Cell.NotApplicable]);
const REACHED: ReadonlySet<Cell> = new Set<Cell>([Cell.Done, Cell.Clean, Cell.Running, Cell.Failed]);

/** The last outcome of one check command group: when it last passed and when it last failed. */
export interface CheckOutcome {
  okAt?: number;
  failAt?: number;
}

/** `last review: 3 findings, 2 fixed, 4m ago` for the card; empty with no review. */
export function reviewNote(review: LocalFacts["review"], now: number): string {
  if (!review) return "";
  const mins = Math.max(0, Math.round((now - review.at) / 60_000));
  const age = mins < 60 ? `${mins}m` : mins < 1440 ? `${Math.round(mins / 60)}h` : `${Math.round(mins / 1440)}d`;
  const fixed = review.fixed === undefined ? "" : `, ${review.fixed} fixed`;

  return `last review: ${review.findings} finding${review.findings === 1 ? "" : "s"}${fixed}, ${age} ago`;
}

/** What the workspace's own tools recorded: check outcomes by command group, the last mob-review panel, and when its fixes were marked done. */
export interface LocalFacts {
  checks?: Record<string, CheckOutcome>;
  review?: { at: number; findings: number; fixed?: number };
  markedAt?: number;
}

/** One claimed PR, as the bar reads it. */
export interface PrFacts {
  status: PrStatus;
  draft: boolean;
  reviewers: readonly ReviewerStatus[];
  layer?: Layer | undefined;
  /** Unset when not read. */
  decision?: Decision | undefined;
  humanThreads?: number | undefined;
  behind?: boolean | undefined;
  head?: string | undefined;
  /** The head commit CI last failed on. */
  ciFailedHead?: string | undefined;
  /** Some check is still running; unset on an older cache, where a `pending` status stands in for it. */
  checksPending?: boolean | undefined;
  /** False when the PR has no checks at all; unset on an older cache. */
  hasChecks?: boolean | undefined;
  /** When the PR's last check finished, epoch ms. */
  ciAt?: number | undefined;
}

export interface ProgressFacts {
  phase?: PhaseRecord | undefined;
  local: LocalFacts;
  pr?: PrFacts | undefined;
  merged: boolean;
  /** The agent is working, so a failed current cell is being fixed. */
  busy: boolean;
}

export interface Progress {
  cells: Record<Stage, Cell>;
  current: Stage;
  /** Every cell up to mergeable is done: the bar turns cyan. */
  mergeable: boolean;
  /** The PR was closed without merging. */
  closed: boolean;
  /** The stage and one detail: `check fixes · lint`, `implement (stack 2/3)`. */
  text: string;
}

const failingGroups = (local: LocalFacts): string[] =>
  Object.entries(local.checks ?? {})
    .filter(([, c]) => c.failAt !== undefined && (c.okAt === undefined || c.failAt > c.okAt))
    .map(([g]) => g)
    .toSorted();

const AI_SILENT: ReadonlySet<string> = new Set(["none", "skipped", "limited", "failed"]);

const MERGED_LOCAL = {
  [Stage.Plan]: Cell.Done,
  [Stage.Implement]: Cell.Done,
  [Stage.Check]: Cell.Done,
  [Stage.CheckFix]: Cell.Done,
  [Stage.Review]: Cell.Done,
  [Stage.ReviewFix]: Cell.Done,
} as const;

const stageCell = (done: boolean, running: boolean): Cell => (done ? Cell.Done : running ? Cell.Running : Cell.Pending);

/** Whether the mob-review result stands for the current work: one from before the phase began (a stale pass) does not. */
function reviewIsCurrent(f: ProgressFacts, phase: Phase | undefined): boolean {
  const { review } = f.local;

  return review !== undefined && (phase !== "mob-review" || f.phase === undefined || review.at >= f.phase.at);
}

function checkFixCell(local: LocalFacts, checked: boolean, hadFail: boolean): Cell {
  if (!checked) return Cell.Pending;

  if (failingGroups(local).length) return Cell.Failed;

  return hadFail ? Cell.Done : Cell.Clean;
}

function reviewFixCell(local: LocalFacts, reviewCurrent: boolean): Cell {
  const { review, markedAt } = local;

  if (!reviewCurrent || !review) return Cell.Pending;

  if (review.findings === 0) return Cell.Clean;

  return markedAt !== undefined && markedAt >= review.at ? Cell.Done : Cell.Failed;
}

function localCells(f: ProgressFacts, prExists: boolean): Pick<Record<Stage, Cell>, "plan" | "implement" | "check" | "check-fix" | "mob-review" | "review-fix"> {
  const phase: Phase | undefined = f.phase?.phase;
  const checks = Object.values(f.local.checks ?? {});
  const checked = checks.length > 0;
  const hadFail = checks.some((c) => c.failAt !== undefined);
  const reviewed = f.local.review !== undefined;
  const reviewCurrent = reviewIsCurrent(f, phase);
  const pastPlan = phase === "implement" || phase === "mob-review" || checked || reviewed || prExists;
  const pastImplement = phase === "mob-review" || reviewed || prExists || (checked && phase !== "implement");

  return {
    plan: stageCell(pastPlan, phase === "plan"),
    implement: stageCell(pastImplement, phase === "implement"),
    check: checked ? Cell.Done : Cell.Pending,
    "check-fix": checkFixCell(f.local, checked, hadFail),
    "mob-review": stageCell(reviewCurrent, phase === "mob-review" && !prExists),
    "review-fix": reviewFixCell(f.local, reviewCurrent),
  };
}

/** Failed while CI fails; once a later head is green, done; green with no failure seen, clean. */
function ciFixCell(pr: PrFacts, ci: Cell): Cell {
  if (pr.status === "failing") {
    return Cell.Failed;
  }

  if (ci !== Cell.Done) {
    return pr.ciFailedHead !== undefined && pr.ciFailedHead !== pr.head ? Cell.Running : Cell.Pending;
  }

  return pr.ciFailedHead !== undefined ? Cell.Done : Cell.Clean;
}

/** The human review cells from `reviewDecision` and human threads; a cache without the decision falls back to whether the PR is mergeable. */
function humanCells(pr: PrFacts): Pick<Record<Stage, Cell>, "human-review" | "human-fix"> {
  const threads = pr.humanThreads ?? 0;

  if (pr.decision === undefined) {
    const approved = pr.status === "mergeable";

    return { "human-review": approved ? Cell.Done : Cell.Pending, "human-fix": threads > 0 ? Cell.Failed : approved ? Cell.Clean : Cell.Pending };
  }

  // a required review with open threads from people has been given: the threads are the work now
  const review = pr.decision === Decision.None ? Cell.NotApplicable : pr.decision === Decision.ReviewRequired && threads === 0 ? Cell.Running : Cell.Done;
  const fix = pr.decision === Decision.ChangesRequested || threads > 0 ? Cell.Failed : review === Cell.Done ? Cell.Clean : review === Cell.NotApplicable ? Cell.NotApplicable : Cell.Pending;

  return { "human-review": review, "human-fix": fix };
}

function remoteCells(pr: PrFacts | undefined, merged: boolean): Pick<Record<Stage, Cell>, "pr" | "ci" | "ci-fix"> {
  if (merged) {
    return { pr: Cell.Done, ci: Cell.Done, "ci-fix": Cell.Clean };
  }

  if (!pr) {
    return { pr: Cell.Pending, ci: Cell.Pending, "ci-fix": Cell.Pending };
  }

  // a conflicting PR runs no checks, so its CI is not known; a pending PR may only wait on a review or a sync
  // no checks after a failure means the new head's checks have not registered yet, not that the repo has none
  const noChecks = pr.hasChecks === false ? (pr.ciFailedHead === undefined ? Cell.NotApplicable : Cell.Pending) : undefined;
  const running = (pr.checksPending ?? pr.status === "pending") ? Cell.Running : Cell.Done;
  const ci = pr.status === "unknown" || pr.status === "conflict" ? Cell.Pending : (noChecks ?? running);

  return {
    pr: pr.draft ? Cell.Running : Cell.Done,
    ci,
    "ci-fix": ci === Cell.NotApplicable ? Cell.NotApplicable : ciFixCell(pr, ci),
  };
}

function peopleCells(pr: PrFacts | undefined, merged: boolean): Pick<Record<Stage, Cell>, "ai-review" | "ai-fix" | "human-review" | "human-fix"> {
  if (merged) {
    return { "ai-review": Cell.Done, "ai-fix": Cell.Clean, "human-review": Cell.Done, "human-fix": Cell.Clean };
  }

  if (!pr) {
    return { "ai-review": Cell.Pending, "ai-fix": Cell.Pending, "human-review": Cell.Pending, "human-fix": Cell.Pending };
  }

  const active = pr.reviewers.filter((r) => !AI_SILENT.has(r.state));
  // CodeRabbit is advisory: its running review is never a stage the PR waits in
  const aiReview = !active.length ? Cell.NotApplicable : active.some((r) => r.state === "reviewing" && r.name !== "CodeRabbit") ? Cell.Running : Cell.Done;
  const feedback = active.some((r) => r.state === "comments" || r.state === "changes");

  return {
    "ai-review": aiReview,
    "ai-fix": feedback ? Cell.Failed : aiReview === Cell.Done ? Cell.Clean : aiReview,
    ...humanCells(pr),
  };
}

function landCells(pr: PrFacts | undefined, merged: boolean): Pick<Record<Stage, Cell>, "sync-main" | "mergeable" | "merged"> {
  if (merged) {
    return { "sync-main": Cell.Done, mergeable: Cell.Done, merged: Cell.Done };
  }

  return {
    "sync-main": pr?.status === "conflict" || pr?.behind ? Cell.Failed : pr && pr.status !== "unknown" ? Cell.Done : Cell.Pending,
    mergeable: pr?.status === "mergeable" ? Cell.Done : Cell.Pending,
    merged: Cell.Pending,
  };
}

/** Each cell from the facts alone, before cells passed over are marked skipped. */
export function rawCells(f: ProgressFacts): Record<Stage, Cell> {
  const closed = f.pr?.status === "closed";
  const pr = closed ? undefined : f.pr;

  // once merged, local findings left open no longer hold the work back
  const local = f.merged ? MERGED_LOCAL : localCells(f, pr !== undefined);
  const remote = remoteCells(pr, f.merged);
  // green CI that finished after every local failure has run the checks again, so those failures no longer hold the card
  const ciAfterFailures = pr?.ciAt !== undefined && failingGroups(f.local).every((k) => (f.local.checks?.[k]?.failAt ?? 0) < (pr.ciAt ?? 0));
  const checkFix = local[Stage.CheckFix] === Cell.Failed && pr && remote.ci === Cell.Done && pr.status !== "failing" && ciAfterFailures ? Cell.Done : local[Stage.CheckFix];

  return { ...local, [Stage.CheckFix]: checkFix, ...remote, ...peopleCells(pr, f.merged), ...landCells(pr, f.merged) };
}

/** A pending cell before the furthest one reached was passed over: the work moved on without it. */
function withSkips(cells: Record<Stage, Cell>): Record<Stage, Cell> {
  const furthest = STAGES.findLastIndex((s) => REACHED.has(cells[s]));

  // SAFETY: the entries map every stage in STAGES, which lists every Stage, so the object has each key once
  return Object.fromEntries(STAGES.map((s, i) => [s, i < furthest && cells[s] === Cell.Pending ? Cell.Skipped : cells[s]])) as Record<Stage, Cell>;
}

/** The first running or failed cell, else the first pending one, else merged. */
function currentOf(cells: Record<Stage, Cell>): Stage {
  return STAGES.find((s) => cells[s] === Cell.Running || cells[s] === Cell.Failed) ?? STAGES.find((s) => !SETTLED.has(cells[s])) ?? Stage.Merged;
}

const layerText = (l: Layer | undefined) => (l ? ` (stack ${l.n}/${l.of})` : "");

function humanFixDetail(pr: PrFacts | undefined): string {
  const threads = pr?.humanThreads ?? 0;
  const parts = [...(pr?.decision === Decision.ChangesRequested ? ["changes requested"] : []), ...(threads > 0 ? [`${threads} unresolved`] : [])];

  return parts.join(", ");
}

const when = (cell: Cell, want: Cell, text: string): string => (cell === want ? text : "");

const reviewerNames = (f: ProgressFacts, states: readonly string[]): string =>
  (f.pr?.reviewers ?? [])
    .filter((r) => states.includes(r.state))
    .map((r) => r.name)
    .join(", ");

/** Each stage's one detail; a stage not listed has none. */
const DETAIL: Partial<Record<Stage, (cell: Cell, f: ProgressFacts) => string>> = {
  [Stage.Implement]: (_, f) => (f.phase?.layer ? `${f.phase.layer.n}/${f.phase.layer.of}` : ""),
  // a key is the repo and the command, split by a tab (`checkKey`)
  [Stage.CheckFix]: (_, f) => [...new Set(failingGroups(f.local).map((k) => commandGroup(k.slice(k.indexOf("\t") + 1))))].join(", "),
  [Stage.ReviewFix]: (_, f) => (f.local.review ? `${f.local.review.findings} finding${f.local.review.findings === 1 ? "" : "s"}` : ""),
  [Stage.Pr]: (cell) => when(cell, Cell.Running, "draft"),
  [Stage.Ci]: (cell) => when(cell, Cell.Running, "running"),
  [Stage.AiReview]: (_, f) => reviewerNames(f, ["reviewing"]),
  [Stage.AiFix]: (_, f) => reviewerNames(f, ["comments", "changes"]),
  [Stage.CiFix]: (cell) => when(cell, Cell.Failed, "failing"),
  [Stage.HumanReview]: (cell) => when(cell, Cell.Running, "waiting"),
  [Stage.HumanFix]: (_, f) => humanFixDetail(f.pr),
  [Stage.SyncMain]: (_, f) => (f.pr?.status === "conflict" ? "conflicts" : f.pr?.behind ? "behind main" : ""),
};

const detailOf = (stage: Stage, cells: Record<Stage, Cell>, f: ProgressFacts): string => DETAIL[stage]?.(cells[stage], f) ?? "";

/** The progress of one PR's work (or the work before a PR). */
export function progressOf(f: ProgressFacts): Progress {
  const raw = withSkips(rawCells(f));
  const current = currentOf(raw);
  // a failed cell the agent is working on is being fixed
  const cells = f.busy && raw[current] === Cell.Failed ? { ...raw, [current]: Cell.Running } : raw;
  const beforeMergeable = STAGES.slice(0, STAGES.indexOf(Stage.Mergeable));
  const mergeable = cells.mergeable === Cell.Done && cells.merged !== Cell.Done && beforeMergeable.every((s) => SETTLED.has(raw[s]));
  const closed = f.pr?.status === "closed";
  const label = mergeable ? STAGE_LABEL.mergeable : STAGE_LABEL[current];
  const detail = mergeable ? "" : detailOf(current, raw, f);
  const text = closed ? "closed PR" : `${label}${detail ? ` · ${detail}` : ""}${layerText(f.pr?.layer)}`;

  return { cells, current, mergeable, closed, text };
}

/** The least advanced of several PRs' progress, so the card shows what is furthest behind. A closed PR sorts last: open work matters more. */
export const leastAdvanced = (list: readonly Progress[]): Progress | undefined =>
  list.toSorted((a, b) => Number(a.closed) - Number(b.closed) || rankOf(a) - rankOf(b))[0];

/** How far a bar has got: a mergeable PR ranks at mergeable, before a merged one, though both have nothing left current. */
const rankOf = (p: Progress): number => STAGES.indexOf(p.mergeable ? Stage.Mergeable : p.current);

type PrLink = Pick<TopLink, "status"> & { pr: Pick<PrInfo, "draft" | "reviewers" | "layer" | "decision" | "humanThreads" | "behind" | "head" | "ciFailedHead" | "checksPending" | "hasChecks" | "ciAt"> };

/** One PR link as the bar reads it. */
const prFactsOfLink = (l: PrLink): PrFacts => ({
  status: l.status ?? "unknown",
  draft: l.pr.draft,
  reviewers: l.pr.reviewers ?? [],
  layer: l.pr.layer,
  decision: l.pr.decision,
  humanThreads: l.pr.humanThreads,
  behind: l.pr.behind,
  head: l.pr.head,
  ciFailedHead: l.pr.ciFailedHead,
  checksPending: l.pr.checksPending,
  hasChecks: l.pr.hasChecks,
  ciAt: l.pr.ciAt,
});

/** The claimed PRs of a top cache, as the bar reads them. */
function prFactsOf(cache: Pick<TopCache, "links">): PrFacts[] {
  return cache.links.flatMap((l) => (l.pr && l.pr.claimed !== false ? [prFactsOfLink({ ...l, pr: l.pr })] : []));
}

/** One PR's progress: a merged PR is fully done. */
const prProgress = (base: Omit<ProgressFacts, "pr" | "merged">, pr: PrFacts): Progress => (pr.status === "merged" ? progressOf({ ...base, merged: true }) : progressOf({ ...base, merged: false, pr }));

/** The group a PR link has reached, for a stack layer's glyph. */
export function groupReached(l: PrLink): StageGroup {
  const p = prProgress({ local: {}, busy: false }, prFactsOfLink(l));

  return GROUP_OF[p.mergeable ? Stage.Mergeable : p.current];
}

/** A workspace's progress from its top cache, phase, local facts and agent state: the least advanced claimed PR, else the work before a PR. */
export function workspaceProgress(cache: Pick<TopCache, "links" | "merged">, phase: PhaseRecord | undefined, local: LocalFacts, busy: boolean): Progress {
  const merged = cache.merged !== undefined && Object.keys(cache.merged).length > 0;
  const base = { phase, local, busy };
  const prs = prFactsOf(cache);

  return (merged || !prs.length ? undefined : leastAdvanced(prs.map((pr) => prProgress(base, pr)))) ?? progressOf({ ...base, merged });
}

/** One drawn cell of the bar: its glyph and colour. */
export interface BarCell {
  glyph: string;
  color: Color;
}

const CELL_LOOK: Record<Cell, BarCell> = {
  [Cell.Done]: { glyph: "■", color: "green" },
  [Cell.Clean]: { glyph: "▪", color: "green" },
  [Cell.Running]: { glyph: "■", color: "yellow" },
  [Cell.Failed]: { glyph: "■", color: "red" },
  [Cell.Pending]: { glyph: "□", color: "grey" },
  [Cell.Skipped]: { glyph: "▪", color: "grey" },
  [Cell.NotApplicable]: { glyph: "▪", color: "grey" },
};

const SEPARATOR: BarCell = { glyph: "│", color: "grey" };

/** The bar as cells, with a separator between groups. A mergeable bar is cyan and a merged one purple, like a merged PR; a failed cell stays red. */
export function barCells(p: Pick<Progress, "cells" | "mergeable">): BarCell[] {
  const tone: Color | undefined = p.mergeable ? "cyan" : p.cells.merged === Cell.Done ? "purple" : undefined;

  return STAGES.flatMap((s, i) => {
    const look = CELL_LOOK[p.cells[s]];
    const cell = tone && look.color !== "grey" && p.cells[s] !== Cell.Failed ? { ...look, color: tone } : look;
    const prev = STAGES[i - 1];

    return prev !== undefined && GROUP_OF[prev] !== GROUP_OF[s] ? [SEPARATOR, cell] : [cell];
  });
}

/** The bar's glyphs without colour. */
export const barText = (cells: readonly BarCell[]): string => cells.map((c) => c.glyph).join("");
