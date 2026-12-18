import type { Color } from "./term";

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

/** The progress of one PR's work, as the server's state machine draws it. */
export interface Progress {
  cells: Record<Stage, Cell>;
  current: Stage;
  /** Every cell up to mergeable is done: the bar turns cyan. */
  mergeable: boolean;
  /** The PR was closed without merging. */
  closed: boolean;
  /** The stage and one detail: `check fixes · lint`, `implement (stack 2/3)`. */
  text: string;
  /** The cells as drawn, with a separator between groups. */
  bar: BarCell[];
}

/** One drawn cell of the bar: its glyph and colour. */
export interface BarCell {
  glyph: string;
  color: Color;
}

/** The bar's glyphs without colour. */
export const barText = (cells: readonly BarCell[]): string => cells.map((c) => c.glyph).join("");
