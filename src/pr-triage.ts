import type { PrRow } from "./pr-rows";
import { duplicatesOf } from "./nudge";
import { nextOf, needsMe, stageOf, type Stage } from "./pr-stage";

/** What to do about one of my open PRs. Every open PR gets exactly one, so none falls through. */
export const Triage = {
  /** Silenced by the user: no action, on purpose. */
  Silenced: "silenced",
  /** A workspace claims it, so its agent, `whip` and the watch own it. */
  Claimed: "claimed",
  /** The watch holds it, and recreates its workspace when a trigger fires. */
  Watched: "watched",
  /** Nothing for me to do yet: CI, a reviewer or the merge queue. */
  Waiting: "waiting",
  /** Needs me and nothing holds it: start a workspace that picks it up. */
  PickUp: "pickup",
  /** Needs me, but its repo is not registered, so no workspace can be started for it. */
  Unregistered: "unregistered",
} as const;

export type Triage = (typeof Triage)[keyof typeof Triage];

/** The PRs one workspace holds, stack layers included. */
export interface TriageClaim {
  ws: string;
  slug: string;
  prs: ReadonlySet<number>;
  iceboxed: boolean;
  /** Its agent is at rest: a duplicate that is idle holds a PR for nothing. */
  idle?: boolean;
  /** A watch entry names this workspace as its PR's own. */
  watched?: boolean;
}

/** A workspace whose PRs another workspace holds as well. */
export interface TriageDuplicate {
  ws: string;
  /** The workspace that keeps the PRs: the one the watch holds, else the larger claim, else an active agent. */
  of: string;
  slug: string;
  prs: number[];
  idle: boolean;
  iceboxed: boolean;
}

/** The workspaces that duplicate another's PRs (every PR they hold is held by the one named in `of`), so the user can remove them. */
export function duplicateHolders(claims: readonly TriageClaim[]): TriageDuplicate[] {
  const slugs = new Set(claims.map((c) => c.slug.toLowerCase()));

  return [...slugs].flatMap((slug) => {
    const mine = claims.filter((c) => c.slug.toLowerCase() === slug && c.prs.size > 0);
    const dupes = duplicatesOf(mine.map((c) => ({ ws: c.ws, prs: c.prs, idle: c.idle ?? false, watched: c.watched ?? false })));

    return mine.flatMap((c) => {
      const of = dupes.get(c.ws);

      return of ? [{ ws: c.ws, of, slug: c.slug, prs: [...c.prs].toSorted((a, b) => a - b), idle: c.idle ?? false, iceboxed: c.iceboxed }] : [];
    });
  });
}

/** One line per duplicate: which workspace repeats which, and whether it is idle. */
export const duplicateLines = (dupes: readonly TriageDuplicate[]): string[] =>
  dupes.map((d) => `duplicate  ${d.ws}  holds ${d.slug}#${d.prs.join(", #")}, which ${d.of} holds too (${d.idle ? "idle" : "active"}${d.iceboxed ? ", iceboxed" : ""}): remove it with overbridge rm ${d.ws}`);

export interface TriageFacts {
  claims: readonly TriageClaim[];
  /** Whether an unpaused watch entry holds `slug#pr`. */
  watched: (slug: string, pr: number) => boolean;
  silenced: (row: PrRow) => boolean;
  /** The registered repo name for a GitHub `owner/name`. */
  repoOf: (slug: string) => string | undefined;
}

export interface TriageEntry {
  url: string;
  slug: string;
  pr: number;
  title: string;
  stage: Stage;
  next: string;
  decision: Triage;
  reason: string;
  /** The workspace that holds it. */
  ws?: string;
  /** The registered repo to start a workspace in. */
  registeredRepo?: string;
  head?: string;
}

const sameSlug = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

function decide(row: PrRow, facts: TriageFacts): Pick<TriageEntry, "decision" | "reason" | "ws" | "registeredRepo"> {
  if (facts.silenced(row)) {
    // silence mutes the PR's badges and the pane's nudges; it never stops the watch, so the PR may still be acted on
    return { decision: Triage.Silenced, reason: facts.watched(row.repo, row.number) ? "silenced: badges muted, still watched" : "silenced: no action" };
  }

  const claim = facts.claims.find((c) => sameSlug(c.slug, row.repo) && c.prs.has(row.number));

  if (claim) {
    return { decision: Triage.Claimed, reason: claim.iceboxed ? `claimed by ${claim.ws} (iceboxed: thaw it)` : `claimed by ${claim.ws}`, ws: claim.ws };
  }

  if (facts.watched(row.repo, row.number)) {
    return { decision: Triage.Watched, reason: "watched: the watch reopens its workspace on a trigger" };
  }

  if (!needsMe(row)) {
    return { decision: Triage.Waiting, reason: `waiting: ${nextOf(row)}` };
  }

  const registeredRepo = facts.repoOf(row.repo);

  if (!registeredRepo) {
    return { decision: Triage.Unregistered, reason: `${nextOf(row)}, but ${row.repo} is not registered (overbridge repo add)` };
  }

  return { decision: Triage.PickUp, reason: `unclaimed: ${nextOf(row)}`, registeredRepo };
}

/** One decision per open PR in `rows`, in the order given; merged rows are left out. */
export function triage(rows: readonly PrRow[], facts: TriageFacts): TriageEntry[] {
  return rows.flatMap((row) => {
    if (row.merged) {
      return [];
    }

    const entry: TriageEntry = { url: row.url, slug: row.repo, pr: row.number, title: row.title, stage: stageOf(row), next: nextOf(row), ...decide(row, facts) };

    return [row.head ? { ...entry, head: row.head } : entry];
  });
}

/** One line per entry for the terminal: decision, PR, then the reason. */
export function triageLines(entries: readonly TriageEntry[]): string[] {
  if (!entries.length) {
    return ["no open PRs"];
  }

  const width = Math.max(...entries.map((e) => e.decision.length));

  return entries.map((e) => `${e.decision.padEnd(width)}  ${e.slug}#${e.pr}  ${e.title}  (${e.reason})`);
}
