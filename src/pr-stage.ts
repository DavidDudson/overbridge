import type { CiState } from "./pr-look";
import type { Color } from "./term";
import { ICON } from "./icons";

/**
 * Where one of my PRs stands, and the one thing to do about it. Pure: the list sections, its Next column, the keys it
 * offers and the sidebar badge all read this, so they agree. The fields are `PrRow`'s, and optional because an older cache lacks the newer ones.
 */
export interface StageInput {
  draft: boolean;
  mergeable?: string | undefined;
  mergeState?: string | undefined;
  ci?: CiState | undefined;
  decision?: string | undefined;
  humanThreads?: number | undefined;
  reviewRequested?: boolean | undefined;
  queued?: boolean | undefined;
  autoMerge?: boolean | undefined;
  merged?: boolean | undefined;
  gated?: boolean | undefined;
}

/** Stages, in the order the list shows them: what needs me first. */
export const Stage = {
  Conflict: "conflict",
  Failing: "failing",
  Changes: "changes",
  Behind: "behind",
  Draft: "draft",
  Running: "running",
  Review: "review",
  Ready: "ready",
  Queued: "queued",
  Merged: "merged",
} as const;

export type Stage = (typeof Stage)[keyof typeof Stage];

const STAGES: readonly Stage[] = Object.values(Stage);

export interface StageLook {
  icon: string;
  /** The second glyph of a pulse, same width as `icon`. */
  alt?: string;
  color: Color;
  title: string;
  /** Orders badge icons, lowest first. */
  rank: number;
}

export const STAGE_LOOK: Record<Stage, StageLook> = {
  conflict: { icon: ICON.Flash, alt: ICON.Fire, color: "red", title: "Conflicting", rank: 0 },
  failing: { icon: ICON.Fail, color: "red", title: "Checks failing", rank: 1 },
  changes: { icon: ICON.Alert, color: "red", title: "Changes requested", rank: 2 },
  behind: { icon: ICON.BranchSync, color: "yellow", title: "Behind base", rank: 3 },
  draft: { icon: ICON.Unknown, color: "grey", title: "Draft", rank: 4 },
  running: { icon: ICON.Pending, color: "yellow", title: "Checks running", rank: 5 },
  review: { icon: ICON.Review, color: "yellow", title: "Needs review", rank: 6 },
  ready: { icon: ICON.Ok, color: "green", title: "Ready to merge", rank: 7 },
  queued: { icon: ICON.Queue, color: "blue", title: "Merge queue", rank: 8 },
  merged: { icon: ICON.Merged, color: "purple", title: "Merged", rank: 9 },
};

/** A thing the panel can do to a PR. */
export const PrAction = { Merge: "merge", Ready: "ready", Update: "update", Rerun: "rerun", Auto: "auto", NoAuto: "no-auto" } as const;

export type PrAction = (typeof PrAction)[keyof typeof PrAction];

/** The key for each action, and its legend word. Pane-only keys, so `keys.ts` (whose keys buttons must avoid) is untouched. */
export const ACTION_KEY: Record<PrAction, { key: string; word: string }> = {
  merge: { key: "m", word: "merge" },
  ready: { key: "y", word: "ready" },
  update: { key: "u", word: "update branch" },
  rerun: { key: "R", word: "rerun failed" },
  auto: { key: "A", word: "auto-merge" },
  "no-auto": { key: "A", word: "stop auto-merge" },
};

/** The @prs pane's watch keys: `w` pauses or resumes a watched PR, `W` wakes its workspace now. Pane-only, like `ACTION_KEY`. */
export const WATCH_KEY = { toggle: "w", wake: "W" } as const;

/** Whether the PR conflicts with its base. */
export const isConflicted = (p: StageInput): boolean => p.mergeable === "CONFLICTING" || p.mergeState === "DIRTY";

/** The first stage that applies. Merged and queued are checked first because they override every other state; auto-merge does not, since it cannot finish while the PR is red, conflicting or blocked. */
export function stageOf(p: StageInput): Stage {
  if (p.merged) return Stage.Merged;

  if (p.queued) return Stage.Queued;

  if (isConflicted(p)) return Stage.Conflict;

  if (p.ci === "failure") return Stage.Failing;

  if (p.decision === "CHANGES_REQUESTED" || (p.humanThreads ?? 0) > 0) return Stage.Changes;

  if (p.mergeState === "BEHIND") return Stage.Behind;

  if (p.draft) return Stage.Draft;

  if (p.ci === "pending") return Stage.Running;

  if (p.decision === "REVIEW_REQUIRED" || p.mergeState === "BLOCKED" || p.gated) return Stage.Review;

  return Stage.Ready;
}

export interface Mergeability {
  ok: boolean;
  label: string;
}

/** Whether GitHub offers its merge button, and one word for why not. Red checks do not count against it: only a state that blocks the button does. */
export function mergeability(p: StageInput): Mergeability {
  if (p.merged) return { ok: false, label: "merged" };

  if (p.queued) return { ok: false, label: "queued" };

  if (isConflicted(p)) return { ok: false, label: "conflict" };

  if (p.draft || p.mergeState === "DRAFT") return { ok: false, label: "draft" };

  if (p.mergeState === "BEHIND") return { ok: false, label: "behind" };

  if (p.mergeState === "BLOCKED") return { ok: false, label: p.decision === "CHANGES_REQUESTED" ? "changes" : p.decision === "REVIEW_REQUIRED" ? "review" : "blocked" };

  if (p.mergeState === "CLEAN" || p.mergeState === "UNSTABLE" || p.mergeState === "HAS_HOOKS") {
    return { ok: true, label: p.ci === "failure" ? "yes CI✗" : p.ci === "pending" ? "yes CI…" : "yes" };
  }

  return { ok: false, label: "?" };
}

/** The actions that make sense for a PR now. */
export function actionsOf(p: StageInput): PrAction[] {
  const stage = stageOf(p);
  const out: PrAction[] = [];

  if (stage === Stage.Ready) out.push(PrAction.Merge);

  if (stage === Stage.Behind) out.push(PrAction.Update);

  if (stage === Stage.Failing) out.push(PrAction.Rerun);

  if (p.draft && !p.merged) out.push(PrAction.Ready);

  if (p.autoMerge) out.push(PrAction.NoAuto);
  else if (stage === Stage.Running || stage === Stage.Review || stage === Stage.Ready) out.push(PrAction.Auto);

  return out;
}

const changesText = (p: StageInput) => (p.decision === "CHANGES_REQUESTED" ? "address review" : `reply to ${p.humanThreads} thread${p.humanThreads === 1 ? "" : "s"}`);

/** The recommended next step: its words for the Next column, and whether taking it is mine rather than waiting on CI or a reviewer. */
function nextStep(p: StageInput): { text: string; mine: boolean } {
  const step = (text: string, mine: boolean) => ({ text: p.autoMerge && !p.queued && !p.merged ? `${text}+auto` : text, mine });
  const stage = stageOf(p);

  switch (stage) {
    case Stage.Merged:
      return step("done", false);
    case Stage.Queued:
      return step("in merge queue", false);
    case Stage.Conflict:
      return step("fix conflicts", true);
    case Stage.Failing:
      return step("rerun or fix CI", true);
    case Stage.Changes:
      return step(changesText(p), true);
    case Stage.Behind:
      return step("update branch", true);
    case Stage.Draft:
      return p.ci === "pending" ? step("wait: CI", false) : step("mark ready", true);
    case Stage.Running:
      return step("wait: CI", false);
    case Stage.Review:
      if (p.decision !== "REVIEW_REQUIRED") return step("blocked by rules", true);

      return p.reviewRequested ? step("wait: reviewer", false) : step("request review", true);
    case Stage.Ready:
      return step("merge", true);
  }
}

export const nextOf = (p: StageInput): string => nextStep(p).text;

/** Whether the next step is mine to take. */
export const needsMe = (p: StageInput): boolean => nextStep(p).mine;

/** Rows grouped by stage, in list order, keeping each group's row order. Empty stages are left out. */
export function sectionsOf<T extends StageInput>(rows: readonly T[]): { stage: Stage; rows: T[] }[] {
  return STAGES.flatMap((stage) => {
    const inStage = rows.filter((r) => stageOf(r) === stage);

    return inStage.length ? [{ stage, rows: inStage }] : [];
  });
}
