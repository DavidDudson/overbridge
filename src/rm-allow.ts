// Safe admin calls the orchestrator's guard allows outright, so Claude's auto-mode classifier never prompts for them.
// `overbridge rm <workspace>` (the Bash command or the `rm` tool, never with force) is allowed on a workspace whose agent marked it
// ready for cleanup (`overbridge cleanup mark`, still live) with nothing uncommitted or unpushed. Pure: the facts come in, a verdict goes out.
import { proposalsText } from "./change-proposal";
import { markLive, type MarkRepo } from "./cleanup-mark";
import { splitCommand } from "./guard-orchestrator";
import { type JsonObject, stringField } from "./json";
import { NAME_RE } from "./paths";
import type { WorkspaceState } from "./state";

export const RM_TOOL = "mcp__overbridge__rm";

/** The workspace named by exactly `overbridge rm <name>` (or `ws rm <name>`): one simple command, no flags, no variable prefix. Anything else is undefined. */
export function rmTargetOfCommand(command: string): string | undefined {
  const split = splitCommand(command);

  if ("reason" in split || split.segments.length !== 1) return undefined;
  const [program, sub, name, ...extra] = split.segments[0]!;

  if ((program !== "overbridge" && program !== "ws") || sub !== "rm" || name === undefined || extra.length || !NAME_RE.test(name)) return undefined;

  return name;
}

/** The workspace named by a call of the `rm` tool without `force`. */
export function rmTargetOfTool(tool: string, input: JsonObject | undefined): string | undefined {
  if (tool !== RM_TOOL || !input) return undefined;
  const workspace = stringField(input, "workspace");
  const others = Object.keys(input).filter((k) => k !== "workspace" && k !== "force");

  if (others.length || (input.force !== undefined && input.force !== false) || workspace === undefined || !NAME_RE.test(workspace)) return undefined;

  return workspace;
}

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

/** What Claude's PreToolUse hook reads to skip the permission prompt for this call. */
interface AllowDecision {
  hookEventName: string;
  permissionDecision: string;
  permissionDecisionReason: string;
  additionalContext?: string;
}

export function allowOutput(ws: string, context?: string): string {
  const out: AllowDecision = {
    hookEventName: "PreToolUse",
    permissionDecision: "allow",
    permissionDecisionReason: `overbridge guard: ${ws} is marked ready for cleanup and holds no unsaved work`,
  };

  if (context) out.additionalContext = context;

  return JSON.stringify({ hookSpecificOutput: out });
}
