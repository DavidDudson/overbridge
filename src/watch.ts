import type { AgentState } from "./agent-state";
import { type DigestWants } from "./watch-digest";
import { DraftHold, failsOnlyWithMain } from "./ci-hold";
import type { PrRow } from "./pr-rows";
import { WATCH_MARKER } from "./watch-turn";
import type { State, WatchEntry, WatchFired, WorkspaceState } from "./state";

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

/** Pause or resume watching `slug#pr`, or let enrollment retake a PR `watch rm` opted out; returns what it did. */
export function toggleWatch(s: State, slug: string, pr: number, nowIso: string): string {
  const key = findWatchKey(s.watching, slug, pr);
  const entry = key ? s.watching?.[key] : undefined;

  if (key && entry) {
    const { paused: _p, ...resumed } = entry;
    s.watching = { ...s.watching, [key]: isPaused(entry) ? resumed : { ...entry, paused: nowIso } };

    return isPaused(entry) ? `watching ${key} again` : `paused watching ${key}`;
  }

  const optedOut = matchWatchKey(s.unwatched ?? [], slug, pr);

  if (optedOut) {
    s.unwatched = (s.unwatched ?? []).filter((k) => k !== optedOut);

    return `${optedOut} is watched again once its workspace finishes`;
  }

  return `${watchKey(slug, pr)} is not watched: the watch takes a PR once its workspace finishes with it open`;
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

/** What holds a PR's conflict and CI triggers back on one tick (`draftHoldOf`, `failsOnlyWithMain`). */
export interface TriggerGate {
  draft: DraftHold;
  /** Checks red on the default branch. */
  mainFailing: readonly string[];
}

export const OPEN_GATE: TriggerGate = { draft: DraftHold.Open, mainFailing: [] };

/** The newest review or comment by a login that matches `bots` after `since` (ISO), with its login. */
export function newBotActivity(row: Pick<PrRow, "activity">, bots: readonly RegExp[], since: string): { login: string; at: string } | undefined {
  return Object.entries(row.activity ?? {})
    .filter(([login, at]) => at > since && bots.some((b) => b.test(login)))
    .map(([login, at]) => ({ login, at }))
    .reduce<{ login: string; at: string } | undefined>((best, a) => (best === undefined || a.at > best.at ? a : best), undefined);
}

/**
 * The triggers `row` fires for `entry`: each once per bot activity, per head commit, or per count of open bot threads.
 * Feedback and conflicts read the PR as it is now (open bot threads, `mergeable`), so what was there before the watch
 * began fires too; only bot activity needs a time to compare with. `gate` holds conflicts and CI back (`TriggerGate`).
 */
export function triggersFor(entry: Pick<WatchEntry, "noticedAt" | "fired">, row: WatchRow, bots: readonly RegExp[], gate: TriggerGate = OPEN_GATE): Trigger[] {
  const head = row.head ?? "";
  const unheld = gate.draft === DraftHold.Open;
  const conflict: Trigger[] = unheld && row.mergeable === "CONFLICTING" && entry.fired?.conflict !== head ? [{ kind: TriggerKind.Conflict, key: head, why: "merge conflict" }] : [];
  const ci: Trigger[] = unheld && row.ci === "failure" && !failsOnlyWithMain(row, gate.mainFailing) && entry.fired?.ci !== head ? [{ kind: TriggerKind.Ci, key: head, why: "CI failed" }] : [];

  return [...feedbackTriggers(entry, row, bots), ...conflict, ...ci];
}

/** The feedback trigger for new bot activity or a new count of open bot threads; none when neither. */
function feedbackTriggers(entry: Pick<WatchEntry, "noticedAt" | "fired">, row: WatchRow, bots: readonly RegExp[]): Trigger[] {
  const activity = newBotActivity(row, bots, entry.noticedAt);
  const threads = row.botThreads ?? 0;
  const newThreads = threads > 0 && entry.fired?.threads !== String(threads);

  if (!activity && !newThreads) return [];

  const why = [activity ? `${activity.login} reviewed or commented` : undefined, newThreads ? `${threads} unresolved bot review thread${threads === 1 ? "" : "s"}` : undefined].filter((w) => w !== undefined).join(", ");
  const trigger: Trigger = { kind: TriggerKind.Feedback, key: activity?.at ?? "", why };

  if (threads > 0) trigger.threads = threads;

  return [trigger];
}

/** `fired` minus what the PR no longer shows, so the same state coming back fires again; `fired` itself when nothing changes. */
export function rearmFired(fired: WatchFired | undefined, row: Pick<WatchRow, "ci" | "botThreads">): WatchFired | undefined {
  const dropThreads = fired?.threads !== undefined && !row.botThreads;
  // `none` can be a list read that missed the rollup, so only a running or passing CI proves the failure went away
  const dropCi = fired?.ci !== undefined && fired.ciRearmed !== fired.ci && (row.ci === "pending" || row.ci === "success");

  if (!fired || (!dropThreads && !dropCi)) {
    return fired;
  }

  const next: WatchFired = { ...fired };

  if (dropThreads) {
    delete next.threads;
  }

  if (dropCi) {
    next.ciRearmed = next.ci;
    delete next.ci;
  }

  return next;
}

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

/** Every claimed repo of `w` with its PR; none for a review environment or the admin workspace. */
export function watchedClaims(w: WorkspaceState): { repo: string; branch: string; pr: number }[] {
  // a review environment holds someone else's PR for the user to decide on: nothing may be sent to it or close it
  if (w.review || w.admin) {
    return [];
  }

  return Object.entries(w.repos).flatMap(([repo, c]) => (c.branch && c.pr !== undefined ? [{ repo, branch: c.branch, pr: c.pr }] : []));
}

/** The branches of the gh stack `branch` sits in, or none when it is in no stack. */
export type LayersOf = (repo: string, branch: string) => readonly string[];

/**
 * The entry `enroll` writes: a new one, or `old` with its notice moved up to `readFromIso`, when the agent's last turn
 * started. Feedback that landed while that turn ran may not have been read, so it still fires.
 * A turn a conflict or CI trigger started never read review comments, so it leaves the notice where it was.
 */
export function enrollEntry(old: WatchEntry | undefined, fresh: Omit<WatchEntry, "since" | "noticedAt">, nowIso: string, readFromIso: string): WatchEntry {
  const heldBack = old?.firedAt !== undefined && old.firedAt <= readFromIso && old.feedbackFired === false;
  const noticedAt = old && (heldBack || old.noticedAt > readFromIso) ? old.noticedAt : readFromIso;
  const turnStartedAt = old?.turnStartedAt !== undefined && old.turnStartedAt > readFromIso ? old.turnStartedAt : readFromIso;

  // a finished workspace is watched as such from here on: its idle workspace may be removed
  const { listed: _listed, ...kept } = old ?? {};

  return { ...kept, ...fresh, since: old?.since ?? nowIso, noticedAt, turnStartedAt };
}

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

/** Stop watching `key` in `s`; returns whether it was watched. */
export function unwatch(s: State, key: string): boolean {
  if (!s.watching?.[key]) {
    return false;
  }

  const { [key]: _gone, ...rest } = s.watching;
  s.watching = rest;

  return true;
}

/** A failed delivery is retried after this long, so a refused checkout does not retry every tick. */
export const WATCH_RETRY_MS = 30 * 60_000;

/** Whether `entry`'s last delivery failed less than `WATCH_RETRY_MS` before `nowMs`. */
export const retryHeld = (entry: Pick<WatchEntry, "failedAt">, nowMs: number): boolean =>
  entry.failedAt !== undefined && nowMs - Date.parse(entry.failedAt) < WATCH_RETRY_MS;

/** `entry` after a failed delivery at `nowIso`: the triggers stay unfired, so they fire again once the retry wait ends. */
export const markFailed = (entry: WatchEntry, failure: string, nowIso: string): WatchEntry => ({ ...entry, failure, failedAt: nowIso });

/** Whether a tick that started at `startedMs` may watch an agent that stopped at `stoppedMs`: only stops after the watch first ran count. */
export const stoppedSinceWatch = (stoppedMs: number | undefined, watchSinceMs: number | undefined): boolean =>
  stoppedMs !== undefined && watchSinceMs !== undefined && stoppedMs >= watchSinceMs;
