// Safe admin calls the orchestrator's guard allows outright, so Claude's auto-mode classifier never prompts for them.
// `overbridge rm <workspace>` (the Bash command or the `rm` tool, never with force) is allowed on a workspace whose agent marked it
// ready for cleanup (`overbridge cleanup mark`, still live) with nothing uncommitted or unpushed. Pure: the facts come in, a verdict goes out.
import { proposalsText } from "./change-proposal";
import { markLive, type MarkRepo } from "./cleanup-mark";
import type { WorkspaceState } from "./state";

export interface RmFacts {
  workspace: WorkspaceState | undefined;
  /** Each claimed repo's HEAD and whether it has a PR (`MarkRepo`). */
  repos: Readonly<Record<string, MarkRepo>>;
  /** Repos holding uncommitted changes or unpushed commits. */
  unsaved: readonly string[];
  openProposals?: number;
}

export type RmVerdict = { ok: true } | { ok: false; reason: string };

/** Whether removing `ws` is safe enough to skip the prompt: a live cleanup mark, nothing unsaved, and not a workspace of a kind that is never removed this way. */
export function rmVerdict(ws: string, f: RmFacts): RmVerdict {
  const w = f.workspace;

  if (!w) return { ok: false, reason: `no workspace named ${ws}` };

  if (w.admin) return { ok: false, reason: "an admin workspace is removed by the user" };

  if (w.review) return { ok: false, reason: "a review environment is removed by the user" };

  if (w.removing) return { ok: false, reason: "it is already being removed" };

  if (!markLive(w.cleanup, f.repos)) return { ok: false, reason: "it is not marked ready for cleanup, or a commit, push or PR since cleared the mark" };

  if (f.unsaved.length) return { ok: false, reason: `it has unsaved work in ${f.unsaved.join(", ")}` };

  if (f.openProposals) return { ok: false, reason: `${proposalsText(f.openProposals)} still wait on the user` };

  return { ok: true };
}
