import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { getRepo, loadRepos } from "./config";
import { metaDir } from "./paths";
import { readPrList } from "./prlist-data";
import { refreshPrList } from "./prlist-refresh";
import { ownerRepo } from "./repo-slug";
import { serverRefreshPrList } from "./server-client";
import { isSilenced, readMentions, readStore } from "./silence";
import { cover, displayStacks } from "./stack";
import { isIceboxed, isRemoving, readState, type State } from "./state";
import { triage, triageLines, type TriageClaim, type TriageEntry } from "./pr-triage";
import { errorMessage, log, OverbridgeError } from "./util";
import { findWatchKey, isPaused } from "./watch";

const USAGE = "usage: overbridge prs triage [--json] [--cached]";

/** The last triage of every open PR: what each one needs, so a PR with no action is a decision, not a gap. */
export const triagePath = () => join(metaDir(), "pr-triage.json");

export interface TriageRecord {
  at: string;
  /** Why the PR list could not be read fresh, when it could not. */
  error?: string;
  entries: TriageEntry[];
}

const slugOf = (repo: string): string | undefined => {
  try {
    return ownerRepo(getRepo(repo).url);
  } catch {
    return undefined;
  }
};

const repoBySlug = (slug: string): string | undefined => {
  const want = slug.toLowerCase();

  try {
    return Object.keys(loadRepos()).find((name) => slugOf(name)?.toLowerCase() === want);
  } catch {
    return undefined;
  }
};

/** Every claim's PRs, widened to the whole stack it sits in. A stack catalog that cannot be read counts only the claimed PR. */
function claimsOf(state: State): TriageClaim[] {
  return Object.entries(state.workspaces).flatMap(([ws, w]) =>
    isRemoving(w)
      ? []
      : Object.entries(w.repos).flatMap(([repo, c]) => {
          const slug = slugOf(repo);

          if (!slug || (!c.branch && c.pr === undefined)) {
            return [];
          }

          const stacks = (() => {
            try {
              return displayStacks(repo);
            } catch {
              return [];
            }
          })();

          const prs = cover(stacks, [c.branch], [c.pr]).prs;

          return [{ ws, slug, prs, iceboxed: isIceboxed(w) }];
        }),
  );
}

function writeRecord(record: TriageRecord) {
  mkdirSync(metaDir(), { recursive: true });
  const tmp = `${triagePath()}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(record, null, 2) + "\n");
  renameSync(tmp, triagePath());
}

/** Triage every open PR from the @prs cache and record the result in `pr-triage.json`. */
export function triageNow(now = new Date()): TriageRecord {
  const state = readState();
  const store = readStore();
  const { mentions } = readMentions();
  const cache = readPrList("prs");

  const entries = triage(cache.rows, {
    claims: claimsOf(state),
    watched: (slug, pr) => {
      const key = findWatchKey(state.watching, slug, pr);
      const entry = key ? state.watching?.[key] : undefined;

      return entry !== undefined && !isPaused(entry);
    },
    silenced: (row) => isSilenced(row, store, mentions),
    repoOf: repoBySlug,
  });

  const record: TriageRecord = cache.error ? { at: now.toISOString(), error: cache.error, entries } : { at: now.toISOString(), entries };

  writeRecord(record);

  return record;
}

/** `overbridge prs triage`: refresh the @prs list (through the server when it runs), then give every open PR one decision. */
export async function triageCommand(args: readonly string[]): Promise<void> {
  const known = new Set(["--json", "--cached"]);

  if (args.some((a) => !known.has(a))) {
    throw new OverbridgeError(USAGE);
  }

  if (!args.includes("--cached")) {
    try {
      const served = await serverRefreshPrList("prs");

      if (!served) refreshPrList("prs");
    } catch (e) {
      log(`prs triage: @prs refresh failed, using the cached list: ${errorMessage(e)}`);
    }
  }

  const record = triageNow();

  if (args.includes("--json")) {
    console.log(JSON.stringify(record, null, 2));
  } else {
    console.log(triageLines(record.entries).join("\n"));

    if (record.error) log(`prs triage: ${record.error}`);
  }
}
