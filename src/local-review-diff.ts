import { branchBase } from "./branch-base";
import { type Chunk, chunksOf, errorChunk } from "./local-review-chunks";
import { worktreePath } from "./paths";
import { getWorkspace, readState } from "./state";
import { run } from "./util";

export const DIFF_TIMEOUT_MS = 20_000;

export interface DiffResult {
  ok: boolean;
  text: string;
}

export interface DiffDeps {
  repos: (ws: string) => string[];
  dir: (ws: string, repo: string) => string;
  base: (dir: string, repo: string) => string;
  diff: (dir: string, base: string) => DiffResult;
}

export function loadChunks(ws: string, deps: DiffDeps): Chunk[] {
  return deps.repos(ws).flatMap((repo) => {
    const dir = deps.dir(ws, repo);
    const base = deps.base(dir, repo);
    const result = deps.diff(dir, base);

    return result.ok ? chunksOf(repo, result.text) : [errorChunk(repo, `could not diff ${repo} against ${base}: ${result.text.trim() || "git failed"}`)];
  });
}

export const realDiffDeps = (): DiffDeps => ({
  repos: (ws) => Object.keys(getWorkspace(readState(), ws).repos).toSorted(),
  dir: worktreePath,
  base: branchBase,
  diff: (dir, base) => {
    const r = run(["git", "-C", dir, "diff", "--no-color", "--no-ext-diff", `${base}...HEAD`], { timeoutMs: DIFF_TIMEOUT_MS });

    return { ok: r.ok, text: r.ok ? r.stdout : r.stderr };
  },
});
