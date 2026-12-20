import type { AgentState } from "./agent-state";
import { type DigestWants } from "./watch-digest";
import type { PrRow } from "./pr-rows";
import { WATCH_MARKER } from "./watch-turn";
import type { State, WatchEntry, WatchFired } from "./state";

/** Pure rules for watching a finished workspace's open PR (`State.watching`); `src/watch-run.ts` runs them. */

/** The `State.watching` key of a PR. */
export const watchKey = (slug: string, pr: number) => `${slug}#${pr}`;

/** How a PR on the @prs list is watched: triggers fire, or the user paused it. */
export const WatchMark = { Watching: "watching", Paused: "paused", Stuck: "stuck" } as const;

export type WatchMark = (typeof WatchMark)[keyof typeof WatchMark];

/** Whether the user paused `entry` from @prs: no trigger fires and its workspace is not removed while idle. */
export const isPaused = (entry: Pick<WatchEntry, "paused">): boolean => entry.paused !== undefined;

/** The one of `keys` naming `slug#pr`, matched without case, since GitHub and a remote URL may spell the owner differently. */
export function matchWatchKey(keys: readonly string[], slug: string, pr: number): string | undefined {
  const want = watchKey(slug, pr).toLowerCase();

  return keys.find((k) => k.toLowerCase() === want);
}

/** The `State.watching` key of `slug#pr`. */
export const findWatchKey = (watching: Readonly<Record<string, WatchEntry>> | undefined, slug: string, pr: number): string | undefined =>
  matchWatchKey(Object.keys(watching ?? {}), slug, pr);

/** Each watched row's mark, by URL. */
export function watchMarks(state: Pick<State, "watching" | "nudges">, rows: readonly Pick<PrRow, "repo" | "number" | "url">[]): Map<string, WatchMark> {
  return new Map(
    rows.flatMap((r) => {
      const key = findWatchKey(state.watching, r.repo, r.number);
      const entry = key ? state.watching?.[key] : undefined;

      const stuck = Object.values(state.nudges ?? {}).some((n) => n.flagged !== undefined && (n.prs ?? []).some((p) => p.toLowerCase() === watchKey(r.repo, r.number).toLowerCase()));

      return entry ? [[r.url, isPaused(entry) ? WatchMark.Paused : stuck ? WatchMark.Stuck : WatchMark.Watching] as const] : [];
    }),
  );
}

/** What brings a watched workspace back. */
export const TriggerKind = { Feedback: "feedback", Conflict: "conflict", Ci: "ci" } as const;

export type TriggerKind = (typeof TriggerKind)[keyof typeof TriggerKind];

export interface Trigger {
  kind: TriggerKind;
  /** For feedback: how many bot review threads were open when it fired. */
  threads?: number;
  /** What it fired for: the newest bot activity time for feedback, the PR head for the others. */
  key: string;
  /** For people: `CodeRabbit commented`, `CI failed`. */
  why: string;
}

/** The row fields a trigger reads. */
export type WatchRow = Pick<PrRow, "url" | "mergeable" | "ci" | "head" | "updatedAt" | "activity" | "botThreads" | "failing" | "checksCut">;

/** `entry` once `triggers` were delivered at `nowIso`: feedback moves the notice on, the others remember the head they fired for. */
export function markFired(entry: WatchEntry, triggers: readonly Trigger[], nowIso: string): WatchEntry {
  const has = (kind: TriggerKind) => triggers.find((t) => t.kind === kind);
  const feedback = has(TriggerKind.Feedback);
  const conflict = has(TriggerKind.Conflict);
  const ci = has(TriggerKind.Ci);
  const fired: WatchFired = { ...entry.fired };

  if (conflict) fired.conflict = conflict.key;

  if (feedback?.threads !== undefined) fired.threads = String(feedback.threads);
  else if (feedback) delete fired.threads;

  if (ci) fired.ci = ci.key;

  const { failure: _f, failedAt: _a, ...rest } = entry;

  return {
    ...rest,
    noticedAt: feedback ? nowIso : entry.noticedAt,
    feedbackFired: feedback !== undefined,
    fired,
    firedAt: nowIso,
    firedFor: triggers.map((t) => t.why).join(", "),
  };
}

/**
 * The triggers a wake from @prs sends: a conflict and failed CI when the PR has them, else a pass over the review feedback.
 * The head-keyed kinds need the head, so the tick knows they fired.
 */
export function manualTriggers(row: Partial<WatchRow>): Trigger[] {
  const head = row.head;
  const conflict: Trigger[] = head && row.mergeable === "CONFLICTING" ? [{ kind: TriggerKind.Conflict, key: head, why: "merge conflict" }] : [];
  const ci: Trigger[] = head && row.ci === "failure" ? [{ kind: TriggerKind.Ci, key: head, why: "CI failed" }] : [];
  const found = [...conflict, ...ci];

  const threads = row.botThreads ?? 0;
  // carry the open count, so the next tick does not send the same threads again
  const feedback: Trigger = { kind: TriggerKind.Feedback, key: "", why: "woken from @prs" };

  if (threads > 0) feedback.threads = threads;

  return found.length ? found : [feedback];
}

/**
 * The task the agent gets. Review feedback goes to `/resolve-feedback`, which also merges the default branch and gets CI
 * green; a conflict alone to `/merge-main`; failed CI alone to a plain request. Each says why, so the agent knows what woke it,
 * names the stack layer to move to when `layer` is given, and ends at the push.
 * A `digest` (`watch-digest.ts`, from the cached PR context bundle) follows the task, so the agent starts with the facts.
 */
export function promptFor(triggers: readonly Trigger[], url: string, digest?: string, layer?: TaskLayer): string {
  const why = `${WATCH_MARKER} ${triggers.map((t) => t.why).join(", ")} on ${url}`;
  const kinds = new Set(triggers.map((t) => t.kind));
  const facts = digest ? ` ${digest}` : "";

  const move = layer ? ` ${layerNote(layer)}` : "";

  if (kinds.has(TriggerKind.Feedback)) {
    return `/resolve-feedback ${url} (${why}).${move}${facts} ${PUSH_AND_STOP}`;
  }

  if (kinds.has(TriggerKind.Conflict)) {
    return `/merge-main (${why}).${move}${facts} ${PUSH_AND_STOP}`;
  }

  return `${why}.${move} Read the failing checks once with \`overbridge pr checks\` (the \`pr_checks\` tool) and fix them.${facts} ${PUSH_AND_STOP}`;
}

/** How every watch task ends: the watch brings the workspace back if CI fails again, so nobody waits on it. */
export const PUSH_AND_STOP = "Then push and stop.";

/** A stack layer the task is about, when the workspace's HEAD sits on another layer. */
export interface TaskLayer {
  repo: string;
  branch: string;
}

const layerNote = (l: TaskLayer): string => `\`${l.branch}\` is a layer of your stack: move to it with \`gh stack up\` or \`gh stack down\`, record it with the \`pr_record\` tool for ${l.repo}, then start.`;

/** What the triggers ask about, for the digest. */
export const wantsOf = (triggers: readonly Trigger[]): DigestWants => ({
  feedback: triggers.some((t) => t.kind === TriggerKind.Feedback),
  conflict: triggers.some((t) => t.kind === TriggerKind.Conflict),
  ci: triggers.some((t) => t.kind === TriggerKind.Ci),
});

/**
 * Agent states with no turn running and nobody being asked. An unknown state is not one: a busy record goes stale while a
 * long tool runs, so a missing state may be an agent still at work.
 */
const RESTING: ReadonlySet<AgentState> = new Set<AgentState>(["empty", "idle", "done", "end"]);

export const isResting = (state: AgentState | undefined): boolean => state !== undefined && RESTING.has(state);

/** Whether a watched workspace whose agent last recorded something at `atMs` (in `state`) has idled past `idleMinutes`. */
export function idleExpired(state: AgentState | undefined, atMs: number | undefined, nowMs: number, idleMinutes: number): boolean {
  return isResting(state) && atMs !== undefined && nowMs - atMs >= idleMinutes * 60_000;
}

/** The branches of the gh stack `branch` sits in, or none when it is in no stack. */
export type LayersOf = (repo: string, branch: string) => readonly string[];

/** Whether `entry`'s workspace still holds the watched branch: claims it, or claims another layer of its stack. */
export function holdsWatchedBranch(state: Pick<State, "workspaces">, entry: WatchEntry, layers?: LayersOf): boolean {
  const claimed = state.workspaces[entry.ws]?.repos[entry.repo]?.branch;

  return claimed !== undefined && (claimed === entry.branch || (layers?.(entry.repo, claimed).includes(entry.branch) ?? false));
}

/** The workspaces the sidebar lists under Watching: each one a watch entry names that still holds that entry's branch. */
export const watchedWorkspaces = (state: Pick<State, "watching" | "workspaces">, layers?: LayersOf): Set<string> =>
  new Set(
    Object.values(state.watching ?? {})
      .filter((e) => !isPaused(e) && holdsWatchedBranch(state, e, layers))
      .map((e) => e.ws),
  );
