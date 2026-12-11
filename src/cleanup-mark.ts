/**
 * The agent's "ready for cleanup" mark: pure liveness rules plus a cheap read of a worktree's HEAD commit.
 * A mark records each repo's HEAD when it was made; it is live only while every repo is still at that commit and no
 * claimed PR exists, so a later commit, push or PR clears it with no hook watching for them.
 */
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { worktreePath } from "./paths";
import type { CleanupMark, WorkspaceState } from "./state";

/** What the liveness check needs of one repo's worktree. */
export interface MarkRepo {
  /** HEAD's commit id; unknown (undefined) reads as moved. */
  sha: string | undefined;
  /** A PR is recorded or found for the repo's claim. */
  pr: boolean;
}

/** Whether `mark` still describes the workspace. A repo the mark does not name, or one whose HEAD moved, makes it stale. */
export function markLive(mark: Pick<CleanupMark, "heads"> | undefined, repos: Readonly<Record<string, MarkRepo>>): boolean {
  if (!mark) return false;

  const named = Object.entries(mark.heads);

  if (!named.length) return false;

  return named.every(([repo, sha]) => repos[repo]?.sha === sha && !repos[repo]?.pr);
}

/** One line for status and the report: the reason, then the follow-up items. */
export const markText = (mark: Pick<CleanupMark, "reason" | "items">): string => (mark.items?.length ? `${mark.reason} (filed ${mark.items.join(", ")})` : mark.reason);

const SHA = /^[0-9a-f]{40,64}$/;

/** Split a comma list of item ids; blanks dropped. */
export const parseItems = (text: string | undefined): string[] => (text ?? "").split(",").map((s) => s.trim()).filter(Boolean);

/**
 * HEAD of the worktree at `wt` from its git files, with no process: a detached HEAD holds the id, an attached one a
 * ref (loose, else packed). Undefined when anything is unreadable, which reads as stale.
 */
export function readHeadSha(wt: string): string | undefined {
  try {
    const pointer = readFileSync(join(wt, ".git"), "utf8");
    const gitdir = resolve(wt, pointer.replace(/^gitdir:/, "").trim());
    const head = readFileSync(join(gitdir, "HEAD"), "utf8").trim();

    if (SHA.test(head)) return head;

    const ref = /^ref: (.+)$/.exec(head)?.[1];

    if (!ref) return undefined;

    const commonFile = join(gitdir, "commondir");
    const common = existsSync(commonFile) ? resolve(gitdir, readFileSync(commonFile, "utf8").trim()) : gitdir;
    const loose = join(common, ref);

    if (existsSync(loose)) {
      const sha = readFileSync(loose, "utf8").trim();

      return SHA.test(sha) ? sha : undefined;
    }

    const packed = join(common, "packed-refs");

    if (!existsSync(packed)) return undefined;

    const line = readFileSync(packed, "utf8").split("\n").find((l) => l.endsWith(` ${ref}`));
    const sha = line?.split(" ")[0];

    return sha && SHA.test(sha) ? sha : undefined;
  } catch {
    return undefined;
  }
}

export function liveMark(ws: string, w: Pick<WorkspaceState, "repos">, mark: Pick<CleanupMark, "heads"> | undefined): boolean {
  const repos = Object.fromEntries(Object.entries(w.repos).map(([repo, c]) => [repo, { sha: readHeadSha(worktreePath(ws, repo)), pr: c.pr !== undefined }]));

  return markLive(mark, repos);
}

export const sameHeads = (a: Record<string, string>, b: Record<string, string>): boolean => Object.keys(a).length === Object.keys(b).length && Object.entries(a).every(([repo, sha]) => b[repo] === sha);

export const awaitsLocalReview = (ws: string, w: WorkspaceState): boolean => w.localReview !== undefined && liveMark(ws, w, w.localReview);

export const hasPr = (w: Pick<WorkspaceState, "repos">): boolean => Object.values(w.repos).some((c) => c.pr !== undefined);
