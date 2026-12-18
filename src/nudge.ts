import { createHash } from "node:crypto";
import { DraftHold, failsOnlyWithMain } from "./ci-hold";
import type { PrRow } from "./pr-rows";

/**
 * Pure rules for nudging an idle workspace whose PR has needs (`src/watch-run.ts` runs them). A nudge is a tailored
 * message that lists what the PR lacks, sent when the agent rests; the same need-set is not sent again until a cooldown
 * has passed, and not at all once it has been sent `max` times (the PR is flagged in @prs instead).
 */

/** A check context as the batched read gives it. */
export interface CheckContext {
  name?: string;
  context?: string;
  status?: string;
  conclusion?: string;
  state?: string;
}

const FAILED_CONCLUSIONS = new Set(["FAILURE", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED"]);
const FAILED_STATES = new Set(["FAILURE", "ERROR"]);

/** Most failing checks a message or row names. */
const MAX_FAILING = 10;

/** The sorted names of the failed checks in `contexts`: a completed check run that failed, or a commit status in error. */
export function failingChecks(contexts: readonly CheckContext[]): string[] {
  const names = contexts.flatMap((c) => {
    const failed = c.status !== undefined ? c.status === "COMPLETED" && FAILED_CONCLUSIONS.has(c.conclusion ?? "") : FAILED_STATES.has(c.state ?? "");
    const name = c.name ?? c.context;

    return failed && name && !/coderabbit/i.test(name) ? [name] : [];
  });

  return [...new Set(names)].toSorted().slice(0, MAX_FAILING);
}

const NeedKind = { Conflict: "conflict", Ci: "ci", Threads: "threads", Behind: "behind", Blocked: "blocked" } as const;

type NeedKind = (typeof NeedKind)[keyof typeof NeedKind];

export interface Need {
  kind: NeedKind;
  /** Stable text the need-set hash reads: same need, same key. */
  key: string;
  /** What the agent reads. */
  text: string;
}

/** The row fields a need reads. */
export type NeedRow = Pick<PrRow, "mergeable" | "mergeState" | "ci" | "botThreads" | "humanThreads" | "decision" | "failing" | "checksCut" | "draft">;

/** What is red on a repo's default branch: its name and the failing checks of its latest run. */
export interface MainBreak {
  branch: string;
  failing: readonly string[];
}

/** The needs of one PR, none when it has none. `main` marks checks also red on the default branch; a held `draft` has no conflict, CI or behind need. */
export function needsOf(row: NeedRow, main?: MainBreak, draft: DraftHold = DraftHold.Open): Need[] {
  const needs: Need[] = [];
  const conflicting = row.mergeable === "CONFLICTING" || row.mergeState === "DIRTY";
  const held = draft === DraftHold.Held;

  if (conflicting && !held) {
    needs.push({ kind: NeedKind.Conflict, key: "conflict", text: "merge conflict with the base branch: run /merge-main" });
  }

  if (row.ci === "failure" && !held) needs.push(ciNeed(row, main));

  const threads = row.botThreads ?? 0;

  if (threads > 0) {
    needs.push({ kind: NeedKind.Threads, key: `threads:${threads}`, text: `${threads} unresolved bot review thread${threads === 1 ? "" : "s"}: run /resolve-feedback` });
  }

  if (row.mergeState === "BEHIND" && !held) {
    needs.push({ kind: NeedKind.Behind, key: "behind", text: "behind the base branch: run /merge-main" });
  }

  const blocked = blockedNeed(row);

  if (blocked && !conflicting) needs.push(blocked);

  return needs;
}

/** The failing-CI need: checks red only here, checks also red on the default branch, or a bare failure. */
function ciNeed(row: NeedRow, main: MainBreak | undefined): Need {
  const failing = row.failing ?? [];
  const red = new Set(main?.failing ?? []);
  const shared = failing.filter((f) => red.has(f));
  const own = failing.filter((f) => !red.has(f));

  const parts = [
    own.length ? `failing checks: ${own.join(", ")}` : undefined,
    shared.length ? `failing checks also red on ${main?.branch ?? "the default branch"}: ${shared.join(", ")}` : undefined,
    !failing.length ? "CI is failing" : undefined,
  ].filter((p) => p !== undefined);

  return { kind: NeedKind.Ci, key: `ci:${failing.join(",")}`, text: parts.join("; ") };
}

/** The need for a PR waiting on a reviewer's decision or on people's threads, none when neither holds. */
function blockedNeed(row: NeedRow): Need | undefined {
  const blocked = [
    row.decision === "CHANGES_REQUESTED" ? "a reviewer requested changes" : undefined,
    (row.humanThreads ?? 0) > 0 ? `${row.humanThreads} unresolved review thread${row.humanThreads === 1 ? "" : "s"} from people (answer or fix them, leave them open for the reviewer)` : undefined,
  ].filter((b) => b !== undefined);

  if (!blocked.length) return undefined;

  return { kind: NeedKind.Blocked, key: `blocked:${blocked.length}:${row.humanThreads ?? 0}:${row.decision ?? ""}`, text: `blocked: ${blocked.join("; ")}` };
}

/** Drop the ci need whose failing checks are all red on the default branch: nothing in the PR can fix them, so it is not a need to act on. */
export function withoutMainOnly(needs: readonly Need[], row: Pick<NeedRow, "failing" | "checksCut">, main: MainBreak | undefined): Need[] {
  if (!failsOnlyWithMain(row, main?.failing ?? [])) {
    return [...needs];
  }

  return needs.filter((n) => n.kind !== NeedKind.Ci);
}

/** A short hash of one unit's need-sets (one per PR, bottom to top): equal while the same things are wrong. */
export function needHash(perPr: readonly { pr: number; needs: readonly Need[] }[]): string {
  const text = perPr.flatMap((p) => (p.needs.length ? [`${p.pr}:${p.needs.map((n) => n.key).toSorted().join("|")}`] : [])).join(";");

  return createHash("sha1").update(text).digest("hex").slice(0, 12);
}

/** What the watch remembers about the last nudge of one unit (a workspace's PR or stack). */
export interface NudgeRecord {
  hash: string;
  /** When it was last sent (ISO). */
  at: string;
  /** Times this same need-set was sent. */
  count: number;
  /** When the PR was flagged as stuck instead of nudged again (ISO). */
  flagged?: string;
  /** A failed delivery (ISO): retried after the cooldown. */
  failedAt?: string;
  /** The PRs (`owner/name#n`) the unit covers, so @prs can mark a flagged one. */
  prs?: string[];
}

export interface NudgeSettings {
  /** Minutes before the same need-set is sent again. */
  cooldownMinutes: number;
  /** Sends of one need-set before the PR is flagged instead. */
  maxNudges: number;
}

export type NudgeDecision = { act: "send" } | { act: "hold"; why: string } | { act: "flag" };

/** Whether to send `hash` now, wait, or stop nagging and flag the PR. */
export function decideNudge(rec: NudgeRecord | undefined, hash: string, nowMs: number, s: NudgeSettings): NudgeDecision {
  if (!rec) return { act: "send" };

  const cooldownMs = s.cooldownMinutes * 60_000;
  const failed = rec.failedAt !== undefined ? Date.parse(rec.failedAt) : undefined;

  if (failed !== undefined && nowMs - failed < cooldownMs) return { act: "hold", why: "a delivery failed lately" };

  if (nowMs - Date.parse(rec.at) < cooldownMs) return { act: "hold", why: "nudged lately" };

  if (rec.hash === hash && rec.count >= s.maxNudges) return { act: "flag" };

  return { act: "send" };
}

/** The record after sending `hash` at `nowIso`: the count grows while the need-set stays the same. */
export const recordSent = (rec: NudgeRecord | undefined, hash: string, nowIso: string): NudgeRecord => ({ hash, at: nowIso, count: rec?.hash === hash ? rec.count + 1 : 1 });

/** One layer of a unit as the message lists it. */
export interface NudgeLayer {
  pr: number;
  url: string;
  needs: readonly Need[];
}

/** Who fixes a main-wide break: the one workspace routed to it, or the others told to leave it. */
export type MainRole = { role: "fixer"; checks: readonly string[]; branch: string } | { role: "other"; fixer: string; checks: readonly string[]; branch: string };

/** The message sent to a workspace, one line (the multiplexer submits on a newline). Layers are listed bottom to top. */
export function nudgeMessage(layers: readonly NudgeLayer[], main?: MainRole): string {
  const needy = layers.filter((l) => l.needs.length);
  const stack = layers.length > 1;
  const lead = stack ? `Your stack has ${layers.length} PRs, work bottom to top, and ${needy.length} of them need you` : `${needy[0]?.url} needs you`;

  const list = needy.map((l, i) => {
    const needs = l.needs.map((n, j) => `(${j + 1}) ${n.text}`).join("; ");

    return stack ? `[${i + 1}] ${l.url}: ${needs}` : needs;
  });

  const mainNote = !main
    ? ""
    : main.role === "fixer"
      ? ` ${main.checks.join(", ")} ${main.checks.length === 1 ? "is" : "are"} red on ${main.branch} itself, and you are the one workspace routed to fix it: open a PR against ${main.branch} for that and say so in your report.`
      : ` ${main.checks.join(", ")} ${main.checks.length === 1 ? "is" : "are"} red on ${main.branch} itself, and ${main.fixer} is routed to fix it: do not fix it here, fix only what is yours, and merge ${main.branch} once it is green.`;

  return [
    `overbridge watch nudge: ${lead}. ${list.join(" ")}`,
    mainNote.trim(),
    "First check whether each CI failure is also red on the default branch (a main-wide break: say so, fix only what is yours, and do not all pile on).",
    "Then merge the default branch, resolve the bot review comments, run checks with `overbridge check`, push, and report what is left.",
  ]
    .filter((p) => p)
    .join(" ");
}

/** One workspace's open PRs that a main-wide break touches. */
export interface MainCandidate {
  ws: string;
  /** Lowest PR number in the unit: the tie-break, so the choice is stable. */
  pr: number;
}

/** The workspace routed to fix a break on one repo: the one already routed when it still has the failure, else the lowest PR. */
export function routeMainFix(candidates: readonly MainCandidate[], previous: string | undefined): string | undefined {
  if (previous && candidates.some((c) => c.ws === previous)) return previous;

  return candidates.toSorted((a, b) => a.pr - b.pr || a.ws.localeCompare(b.ws))[0]?.ws;
}

/**
 * Which of two workspaces holding the same PR keeps it: the one the watch holds, then the one covering more PRs
 * (a stack over a single layer), then an active agent over an idle one, then the name.
 */
export interface Holder {
  ws: string;
  prs: ReadonlySet<number>;
  idle: boolean;
  /** The watch's own workspace for this PR. */
  watched: boolean;
}

function holderOrder(a: Holder, b: Holder): number {
  return Number(b.watched) - Number(a.watched) || b.prs.size - a.prs.size || Number(a.idle) - Number(b.idle) || a.ws.localeCompare(b.ws);
}

/** The workspaces among `holders` (all one repo) that duplicate another: every PR they hold another keeps. Each maps to the one it duplicates. */
export function duplicatesOf(holders: readonly Holder[]): Map<string, string> {
  const out = new Map<string, string>();
  const sorted = holders.toSorted(holderOrder);

  sorted.forEach((h, i) => {
    const keeper = sorted.slice(0, i).find((k) => k.ws !== h.ws && [...h.prs].every((p) => k.prs.has(p)));

    if (keeper) out.set(h.ws, keeper.ws);
  });

  return out;
}
