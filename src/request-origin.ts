// Where the agent's current turn came from, kept for `overbridge request` to read. The agent hook writes it, so it imports node builtins,
// json.ts and watch-turn.ts only.
//
// A turn is tainted when text an outsider can write may have steered it: a task the watch typed (it quotes PR feedback), a message
// from another session, or a tool that read GitHub, the web or an MCP server. Taint is a flag for the person approving, not a
// boundary: a repository file can carry an injection too, which is why the argv is always shown whole.
import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString, numberField, parseJson, stringField } from "./json";
import { isWatchPrompt } from "./watch-turn";

export interface Origin {
  turn: string;
  session?: string;
  /** Why the turn is tainted; empty for a turn the user typed. */
  taint: string[];
  at: number;
}

export const originPath = (meta: string, ws: string): string => join(meta, "agent", `${ws}.origin.json`);

const MESSAGE_MARKERS = ["<teammate-message", "<task-notification", "<cross-session-message"];

/** The taint a prompt carries by itself. */
export function promptTaint(prompt: string | undefined): string[] {
  const taint: string[] = [];

  if (isWatchPrompt(prompt)) taint.push("the turn began with a task the watch typed from PR feedback");

  if (prompt !== undefined && MESSAGE_MARKERS.some((m) => prompt.includes(m))) taint.push("the turn began with a message from another session");

  return taint;
}

const EXTERNAL_TOOL = /^(?:WebFetch|WebSearch|mcp__.+)$/;
const EXTERNAL_BASH = /\b(?:gh\s+(?:(?:pr|issue)\s+(?:view|diff|list|status|comment)|api|run\s+(?:view|download)|search|release\s+view)|jira\b|curl\b|wget\b|overbridge\s+item\b)/;

/** The taint a tool call adds: it read text from GitHub, the web or an MCP server. */
export function toolTaint(tool: string | undefined, command: string | undefined): string | undefined {
  if (tool !== undefined && EXTERNAL_TOOL.test(tool)) return `this turn read text through ${tool.startsWith("mcp__") ? "an MCP tool" : tool}`;

  if (tool === "Bash" && command !== undefined && EXTERNAL_BASH.test(command)) return "this turn read GitHub or web text through a shell command";

  return undefined;
}

export function readOrigin(meta: string, ws: string): Origin | undefined {
  try {
    const raw = parseJson(readFileSync(originPath(meta, ws), "utf8"));

    if (!isJsonObject(raw)) return undefined;
    const turn = stringField(raw, "turn");
    const at = numberField(raw, "at");
    const taint = Array.isArray(raw.taint) && raw.taint.every(isJsonString) ? raw.taint : undefined;

    if (turn === undefined || at === undefined || taint === undefined) return undefined;
    const origin: Origin = { turn, taint, at };
    const session = stringField(raw, "session");

    if (session !== undefined) origin.session = session;

    return origin;
  } catch {
    return undefined;
  }
}

function write(meta: string, ws: string, origin: Origin) {
  mkdirSync(join(meta, "agent"), { recursive: true });
  const tmp = `${originPath(meta, ws)}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(origin), { mode: 0o600 });
  renameSync(tmp, originPath(meta, ws));
}

/** On a hook event: a prompt or session start opens a turn, a tool call that read outside text taints it. */
export function recordOrigin(meta: string, ws: string, event: string, input: { prompt?: string; session_id?: string; tool_name?: string; command?: string }, now = Date.now()): void {
  if (event === "UserPromptSubmit" || event === "SessionStart") {
    const origin: Origin = { turn: randomUUID(), taint: promptTaint(input.prompt), at: now };

    if (input.session_id) origin.session = input.session_id;
    write(meta, ws, origin);

    return;
  }

  if (event !== "PostToolUse") return;
  const reason = toolTaint(input.tool_name, input.command);

  if (!reason) return;
  const current = readOrigin(meta, ws);

  if (current?.taint.includes(reason)) return;
  const origin: Origin = { turn: current?.turn ?? randomUUID(), taint: [...(current?.taint ?? []), reason], at: current?.at ?? now };
  const session = input.session_id ?? current?.session;

  if (session) origin.session = session;
  write(meta, ws, origin);
}
