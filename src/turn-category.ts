/**
 * What a turn was accomplishing, pure and light: one category per turn, from the prompt's first line (a slash command, a watch task, a
 * finished background task), the labels of what it ran (skills, Bash programs) and what it did (edits, checks, reads). The categories
 * follow the sidebar card's stages (`section:step` in `progress.ts`) and add the ones a card cannot see: exploring, waiting, delegating.
 * The turns panel shows one per turn and sums them (`categoryTotals`).
 */
import { Goal, goalOf } from "./status-goal";

export const Category = {
  Plan: "planning",
  Explore: "exploring",
  Implement: "implementing",
  Validate: "validating",
  Review: "reviewing",
  Feedback: "feedback",
  Sync: "syncing main",
  Ci: "fixing CI",
  Ship: "shipping",
  Delegate: "delegating",
  Wait: "waiting",
  Other: "other",
} as const;

export type Category = (typeof Category)[keyof typeof Category];

/** The facts of a turn the classifier reads: a subset of `TurnEntry`. */
export interface CategoryFacts {
  prompt: string;
  /** Tool name and count. */
  tools: readonly (readonly [string, number])[];
  /** Skill names and Bash labels the turn ran. */
  labels: readonly string[];
  checks: number;
  files: number;
}

const GOAL_CATEGORY: Record<Goal, Category> = {
  [Goal.Feedback]: Category.Feedback,
  [Goal.Conflicts]: Category.Sync,
  [Goal.Ci]: Category.Ci,
  [Goal.Review]: Category.Review,
  [Goal.Ship]: Category.Ship,
};

const EDIT_TOOLS = new Set(["Edit", "Write", "MultiEdit", "NotebookEdit"]);
const READ_TOOLS = new Set(["Read", "Grep", "Glob", "LSP", "WebSearch", "WebFetch"]);
const WAIT_TOOLS = new Set(["Poll", "Monitor", "ScheduleWakeup", "TaskOutput", "TaskStop"]);
const PLAN_TOOLS = new Set(["EnterPlanMode", "ExitPlanMode", "AskUserQuestion", "TodoWrite"]);
const REVIEW_SKILL = /review/;
const SHIP_LABEL = /^(?:ship|git push|gh pr create|gh pr)/;

/** What a finished background task's notification says it was, from its `task: <summary>` title; undefined for any other prompt. */
function notificationCategory(prompt: string): Category | undefined {
  if (!prompt.startsWith("task: ")) return undefined;

  const text = prompt.toLowerCase();

  if (/\b(?:check|test|lint|tsc|typecheck|build|vitest|nx|just)\b/.test(text)) return Category.Validate;

  if (/\b(?:ci|pr-checks|pr checks|workflow|run)\b/.test(text)) return Category.Ci;

  if (/\b(?:review|panel)\b/.test(text)) return Category.Review;

  return undefined;
}

const count = (facts: CategoryFacts, names: ReadonlySet<string>) => facts.tools.reduce((n, [tool, c]) => n + (names.has(tool) ? c : 0), 0);

/** The category of a turn. A stated goal wins, then a finished task's name, then the work the turn did, strongest signal first. */
export function categoryOf(facts: CategoryFacts): Category {
  const goal = goalOf(facts.prompt);

  if (goal) return GOAL_CATEGORY[goal];

  const named = notificationCategory(facts.prompt);

  if (named) return named;

  if (facts.labels.some((l) => REVIEW_SKILL.test(l))) return Category.Review;

  if (facts.labels.some((l) => SHIP_LABEL.test(l))) return Category.Ship;

  if (facts.checks > 0) return Category.Validate;

  const calls = facts.tools.reduce((n, [, c]) => n + c, 0);

  if (count(facts, EDIT_TOOLS) > 0 || facts.files > 0) return Category.Implement;

  if (count(facts, PLAN_TOOLS) > 0) return Category.Plan;

  if (count(facts, new Set(["Agent", "Task", "Workflow"])) > 0) return Category.Delegate;

  if (calls > 0 && count(facts, WAIT_TOOLS) * 2 >= calls) return Category.Wait;

  if (count(facts, READ_TOOLS) > 0) return Category.Explore;

  return Category.Other;
}

/** One category's share of the panel. */
export interface CategoryRow {
  category: Category;
  turns: number;
  ms: number;
  /** Context plus output tokens of the turns that have a usage record. */
  tokens: number;
  output: number;
}

export interface CategoryTotals {
  rows: CategoryRow[];
  total: CategoryRow;
}

/** The rows per category, longest time first (ties by tokens, then name), with a total. Categories with no turn are left out. */
export function categoryTotals(turns: readonly { category: Category; durationMs: number; tokens?: number; output?: number }[]): CategoryTotals {
  const by = new Map<Category, CategoryRow>();
  const total: CategoryRow = { category: Category.Other, turns: 0, ms: 0, tokens: 0, output: 0 };

  for (const t of turns) {
    const row = by.get(t.category) ?? { category: t.category, turns: 0, ms: 0, tokens: 0, output: 0 };

    for (const r of [row, total]) {
      r.turns++;
      r.ms += t.durationMs;
      r.tokens += t.tokens ?? 0;
      r.output += t.output ?? 0;
    }

    by.set(t.category, row);
  }

  const rows = [...by.values()].sort((a, b) => b.ms - a.ms || b.tokens - a.tokens || a.category.localeCompare(b.category));

  return { rows, total };
}
