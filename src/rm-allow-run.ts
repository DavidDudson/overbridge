// The facts `rm-allow.ts` judges, read from state and git. Loaded only when a call names `overbridge rm`, since it pulls in git.
import { readHeadSha } from "./cleanup-mark";
import { unsavedRepos } from "./icebox";
import { worktreePath } from "./paths";
import { readState } from "./state";
import type { RmFacts } from "./rm-allow";

export function gatherRmFacts(ws: string): RmFacts {
  const workspace = readState().workspaces[ws];

  if (!workspace) return { workspace, repos: {}, unsaved: [] };
  const repos = Object.fromEntries(Object.entries(workspace.repos).map(([repo, claim]) => [repo, { sha: readHeadSha(worktreePath(ws, repo)), pr: claim.pr !== undefined }]));

  return { workspace, repos, unsaved: unsavedRepos(ws) };
}
