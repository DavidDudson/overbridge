import type { AgentState } from "./agent-state";
import type { PrRow } from "./pr-rows";
import type { State, WatchEntry, WatchFired, WorkspaceState } from "./state";

/**
 * Watching: how a workspace finishes once its PR is open (the pure rules; `src/watch-run.ts` runs them).
 * A workspace whose agent stopped with nothing unsaved and its one PR open is watched: the PR goes into
 * `State.watching`, and the sidebar lists the workspace under Watching. Once its agent has been at rest for
 * `watch.idle-minutes` the workspace is removed (worktree and claim), and the entry stays. A trigger read from the
 * @prs list (a configured bot reviewed or commented after the last notice, a conflict, or failed CI on a new head)
 * sends the workspace's agent a task, or recreates the workspace under the same name with `--continue` and that task.
 */

/** The `State.watching` key of a PR. */
export const watchKey = (slug: string, pr: number) => `${slug}#${pr}`;

/** What brings a watched workspace back. */
export const TriggerKind = { Feedback: "feedback", Conflict: "conflict", Ci: "ci" } as const;

export type TriggerKind = (typeof TriggerKind)[keyof typeof TriggerKind];

export interface Trigger {
  kind: TriggerKind;
  /** What it fired for: the newest bot activity time for feedback, the PR head for the others. */
  key: string;
  /** For people: `CodeRabbit commented`, `CI failed`. */
  why: string;
}

/** The row fields a trigger reads. */
export type WatchRow = Pick<PrRow, "url" | "mergeable" | "ci" | "head" | "activity">;

/** The newest review or comment by a login that matches `bots` after `since` (ISO), with its login. */
export function newBotActivity(row: Pick<PrRow, "activity">, bots: readonly RegExp[], since: string): { login: string; at: string } | undefined {
  return Object.entries(row.activity ?? {})
    .filter(([login, at]) => at > since && bots.some((b) => b.test(login)))
    .map(([login, at]) => ({ login, at }))
    .reduce<{ login: string; at: string } | undefined>((best, a) => (best === undefined || a.at > best.at ? a : best), undefined);
}

/** The triggers `row` fires for `entry`: each once per bot activity or per head commit. */
export function triggersFor(entry: Pick<WatchEntry, "noticedAt" | "fired">, row: WatchRow, bots: readonly RegExp[]): Trigger[] {
  const head = row.head ?? "";
  const activity = newBotActivity(row, bots, entry.noticedAt);
  const feedback: Trigger[] = activity ? [{ kind: TriggerKind.Feedback, key: activity.at, why: `${activity.login} reviewed or commented` }] : [];
  const conflict: Trigger[] = row.mergeable === "CONFLICTING" && entry.fired?.conflict !== head ? [{ kind: TriggerKind.Conflict, key: head, why: "merge conflict" }] : [];
  const ci: Trigger[] = row.ci === "failure" && entry.fired?.ci !== head ? [{ kind: TriggerKind.Ci, key: head, why: "CI failed" }] : [];

  return [...feedback, ...conflict, ...ci];
}

/** `entry` once `triggers` have fired at `nowIso`: feedback moves the notice on, the others remember the head they fired for. */
export function markFired(entry: WatchEntry, triggers: readonly Trigger[], nowIso: string): WatchEntry {
  const has = (kind: TriggerKind) => triggers.find((t) => t.kind === kind);
  const conflict = has(TriggerKind.Conflict);
  const ci = has(TriggerKind.Ci);
  const fired: WatchFired = { ...entry.fired };

  if (conflict) fired.conflict = conflict.key;

  if (ci) fired.ci = ci.key;

  return {
    ...entry,
    noticedAt: has(TriggerKind.Feedback) ? nowIso : entry.noticedAt,
    fired,
    firedAt: nowIso,
    firedFor: triggers.map((t) => t.why).join(", "),
  };
}

/**
 * The task the agent gets. Review feedback goes to `/resolve-feedback`, which also merges the default branch and gets CI
 * green; a conflict alone to `/merge-main`; failed CI alone to a plain request. Each says why, so the agent knows what woke it.
 */
export function promptFor(triggers: readonly Trigger[], url: string): string {
  const why = `overbridge watch: ${triggers.map((t) => t.why).join(", ")} on ${url}`;
  const kinds = new Set(triggers.map((t) => t.kind));

  if (kinds.has(TriggerKind.Feedback)) {
    return `/resolve-feedback ${url} (${why})`;
  }

  if (kinds.has(TriggerKind.Conflict)) {
    return `/merge-main (${why}). Then push, and fix CI if it fails.`;
  }

  return `${why}. Read the failing checks with \`overbridge pr-checks\`, fix them, and push.`;
}

/** Agent states with no turn running and nobody being asked: a watched workspace in one may be removed or sent a task. */
const RESTING: ReadonlySet<AgentState | undefined> = new Set<AgentState | undefined>([undefined, "empty", "idle", "done", "end"]);

export const isResting = (state: AgentState | undefined): boolean => RESTING.has(state);

/** Whether a watched workspace whose agent last recorded something at `atMs` (in `state`) has idled past `idleMinutes`. */
export function idleExpired(state: AgentState | undefined, atMs: number | undefined, nowMs: number, idleMinutes: number): boolean {
  return isResting(state) && atMs !== undefined && nowMs - atMs >= idleMinutes * 60_000;
}

/** What decides whether a workspace is watched. */
export interface EnrollFacts {
  state: AgentState | undefined;
  /** Every claimed PR is open, and none has merged. */
  prOpen: boolean;
  /** No uncommitted or unpushed work; read last, since it runs git. */
  clean: () => boolean;
}

/** A workspace is watched once its agent has stopped, everything is pushed and its PR is open. */
export const shouldWatch = (f: EnrollFacts): boolean => f.state === "done" && f.prOpen && f.clean();

/** The one claimed repo of `w` with its PR, or undefined when it holds none or several. */
export function watchedClaim(w: WorkspaceState): { repo: string; branch: string; pr: number } | undefined {
  const claims = Object.entries(w.repos).flatMap(([repo, c]) => (c.branch && c.pr !== undefined ? [{ repo, branch: c.branch, pr: c.pr }] : []));
  const branches = Object.values(w.repos).filter((c) => c.branch).length;

  return claims.length === 1 && branches === 1 ? claims[0] : undefined;
}

/** The entry `enroll` writes: a new one, or `old` with its notice moved up to `stoppedAtIso` (the agent read what came before). */
export function enrollEntry(old: WatchEntry | undefined, fresh: Omit<WatchEntry, "since" | "noticedAt">, nowIso: string, stoppedAtIso: string): WatchEntry {
  const noticedAt = old && old.noticedAt > stoppedAtIso ? old.noticedAt : stoppedAtIso;

  return { ...old, ...fresh, since: old?.since ?? nowIso, noticedAt };
}

/** The workspaces the sidebar lists under Watching: each one a watch entry names that still holds that entry's branch. */
export function watchedWorkspaces(state: Pick<State, "watching" | "workspaces">): Set<string> {
  return new Set(
    Object.values(state.watching ?? {})
      .filter((e) => state.workspaces[e.ws]?.repos[e.repo]?.branch === e.branch)
      .map((e) => e.ws),
  );
}

/** The entries whose workspace is gone: the sidebar's rows under the divider. */
export const dormantEntries = (state: Pick<State, "watching" | "workspaces">): WatchEntry[] =>
  Object.values(state.watching ?? {})
    .filter((e) => state.workspaces[e.ws] === undefined)
    .toSorted((a, b) => a.ws.localeCompare(b.ws));
