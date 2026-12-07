import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { registeredSlug, repoBySlug } from "./config";
import { metaDir } from "./paths";
import { readPrList } from "./prlist-data";
import { refreshPrList } from "./prlist-refresh";
import { serverRefreshPrList } from "./server-client";
import { isSilenced, readMentions, readStore } from "./silence";
import { cover, displayStacks, type Stack } from "./stack";
import { isIceboxed, isRemoving, readState, type State } from "./state";
import { duplicateHolders, duplicateLines, triage, triageLines, type TriageClaim, type TriageDuplicate, type TriageEntry } from "./pr-triage";
import { readAgentDetail } from "./agent-state";
import { isResting } from "./watch";
import { errorMessage, log, OverbridgeError } from "./util";
import { findWatchKey, isPaused } from "./watch";

const USAGE = "usage: overbridge prs triage [--json] [--cached]";

/** The last triage of every open PR: what each one needs, so a PR with no action is a decision, not a gap. */
export const triagePath = () => join(metaDir(), "pr-triage.json");

export interface TriageRecord {
  at: string;
  /** When the @prs list the decisions came from was read; absent when it never was. */
  listAt?: string;
  /** Why the PR list could not be read fresh, when it could not: the decisions may be out of date. */
  error?: string;
  entries: TriageEntry[];
  /** Workspaces holding PRs another workspace holds too. */
  duplicates?: TriageDuplicate[];
}

export interface ClaimReaders {
  slugOf: (repo: string) => string | undefined;
  /** A repo's stacks; throws when its catalog cannot be read. */
  stacksOf: (repo: string) => Stack[];
  /** Whether `ws`'s agent is at rest; unread means not idle. */
  idle?: (ws: string) => boolean;
}

/** Every claim's PRs, widened to the whole stack it sits in. A stack catalog that cannot be read counts only the claimed PR. */
export function claimsOf(state: Pick<State, "workspaces" | "watching">, readers: ClaimReaders): TriageClaim[] {
  const stacksOr = (repo: string): Stack[] => {
    try {
      return readers.stacksOf(repo);
    } catch {
      return [];
    }
  };

  return Object.entries(state.workspaces).flatMap(([ws, w]) => {
    if (isRemoving(w)) {
      return [];
    }

    return Object.entries(w.repos).flatMap(([repo, c]) => {
      const slug = readers.slugOf(repo);

      if (!slug || (!c.branch && c.pr === undefined)) {
        return [];
      }

      const held = Object.values(state.watching ?? {}).some((e) => e.ws === ws && e.slug.toLowerCase() === slug.toLowerCase());

      return [{ ws, slug, prs: cover(stacksOr(repo), [c.branch], [c.pr]).prs, iceboxed: isIceboxed(w), idle: readers.idle?.(ws) ?? false, watched: held }];
    });
  });
}

/** Whether an unpaused watch entry holds `slug#pr`. */
export function watchedIn(state: Pick<State, "watching">): (slug: string, pr: number) => boolean {
  return (slug, pr) => {
    const key = findWatchKey(state.watching, slug, pr);
    const entry = key ? state.watching?.[key] : undefined;

    return entry !== undefined && !isPaused(entry);
  };
}

function writeRecord(record: TriageRecord) {
  mkdirSync(metaDir(), { recursive: true });
  const tmp = `${triagePath()}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(record, null, 2) + "\n");
  renameSync(tmp, triagePath());
}

/** Triage every open PR from the @prs cache and record the result in `pr-triage.json`; `refreshError` is a failed refresh the cache does not show. */
export function triageNow(now = new Date(), refreshError?: string): TriageRecord {
  const state = readState();
  const store = readStore();
  const { mentions } = readMentions();
  const cache = readPrList("prs");

  const claims = claimsOf(state, { slugOf: registeredSlug, stacksOf: displayStacks, idle: (ws) => isResting(readAgentDetail(ws)?.state) });

  const entries = triage(cache.rows, {
    claims,
    watched: watchedIn(state),
    silenced: (row) => isSilenced(row, store, mentions),
    repoOf: repoBySlug,
  });

  const error = cache.error ?? refreshError ?? (cache.at ? undefined : "the @prs list has never been read");

  const record: TriageRecord = { at: now.toISOString(), entries };
  const duplicates = duplicateHolders(claims);

  if (duplicates.length) record.duplicates = duplicates;

  const readAt = cache.fullAt ?? cache.at;

  if (readAt) {
    record.listAt = new Date(readAt).toISOString();
  }

  if (error) {
    record.error = error;
  }

  return record;
}

/** Refresh the @prs list through the server when it runs, else in this process; returns why it failed, if it did. */
async function refreshList(): Promise<string | undefined> {
  try {
    const served = await serverRefreshPrList("prs");

    if (!served) {
      refreshPrList("prs");

      return undefined;
    }

    return served.ok ? undefined : served.error;
  } catch (e) {
    return errorMessage(e);
  }
}

/** `overbridge prs triage`: refresh the @prs list, then give every open PR one decision and record it. */
export async function triageCommand(args: readonly string[]): Promise<void> {
  const known = new Set(["--json", "--cached"]);

  if (args.some((a) => !known.has(a))) {
    throw new OverbridgeError(USAGE);
  }

  const refreshError = args.includes("--cached") ? undefined : await refreshList();
  const record = triageNow(new Date(), refreshError);

  writeRecord(record);

  if (args.includes("--json")) {
    console.log(JSON.stringify(record, null, 2));
  } else {
    console.log([...triageLines(record.entries), ...duplicateLines(record.duplicates ?? [])].join("\n"));

    if (record.error) {
      log(`prs triage: ${record.error}; the decisions come from the list read at ${record.listAt ?? "never"}`);
    }
  }
}
