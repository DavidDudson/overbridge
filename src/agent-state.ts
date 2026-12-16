import { mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonNumber, isJsonObject, numberField, parseJson, stringField, type JsonObject, type JsonValue } from "./json";
import { metaDir } from "./paths";
import { pidAlive } from "./proc";
import { ICON } from "./icons";

/**
 * What a workspace's agent is doing. `empty` is a session just started or cleared: no conversation to lose. `bg` is never recorded: it is `done` read while background
 * tasks recorded at the end of the turn are still running.
 */
const AGENT_STATES = ["empty", "idle", "busy", "done", "bg", "waiting", "end"] as const;

export type AgentState = (typeof AGENT_STATES)[number];

/** Why a Claude session ended: the `reason` of Claude's SessionEnd hook. */
export const EndReason = {
  Clear: "clear",
  Resume: "resume",
  Logout: "logout",
  PromptInputExit: "prompt_input_exit",
  Other: "other",
} as const;

export type EndReason = (typeof EndReason)[keyof typeof EndReason];

/**
 * Whether a session that ended for `reason` was closed on purpose, so its workspace can go. Quitting tmux or
 * rebooting also ends every session (reason `other`), and those workspaces resume when the session is relaunched.
 */
const endedForGood = (reason: string | undefined): boolean => reason === EndReason.PromptInputExit;

/** Agent states with no turn in progress: removing the workspace cannot cut off work. */
export const AT_REST: ReadonlySet<AgentState | undefined> = new Set<AgentState | undefined>([undefined, "empty", "idle", "done", "end"]);

/** Shown when no state has been recorded, or it has gone stale. */
export const UNKNOWN_GLYPH = "·";

export const GLYPHS: Record<AgentState, string> = {
  empty: ICON.New,
  idle: ICON.Idle,
  busy: ICON.Sync,
  done: ICON.Done,
  bg: ICON.Hourglass,
  waiting: ICON.Question,
  end: ICON.Fail,
};

/** States that want the user, most urgent first: what `overbridge next` cycles through. */
export const ATTENTION: readonly AgentState[] = ["waiting", "done", "bg"];

/**
 * A recorded state older than this is dropped. `busy` is refreshed by every tool call, so a
 * stale one means the agent died mid-turn; most states are dropped after a day. `end` never goes stale: an ended
 * workspace with unsaved work keeps its mark until the work is pushed or thrown away.
 */
export const STALE_MS: Record<AgentState, number> = {
  empty: 24 * 3600_000,
  idle: 24 * 3600_000,
  busy: 10 * 60_000,
  done: 24 * 3600_000,
  bg: 24 * 3600_000,
  waiting: 24 * 3600_000,
  end: Infinity,
};

/**
 * `<meta>/agent/<ws>.json`, written by the agent hook as `{"state": "...", "at": <ms>, "since": <ms>, "bg": [pid...], "reason": "...", "tool": "...",
 * "goal": "...", "action": "...", "actionSince": <ms>}`. `goal` (what the turn is after, from its prompt) lasts the turn; `action` (the running tool call)
 * and its start `actionSince` last the call.
 */
export const agentStatePath = (meta: string, ws: string) => join(meta, "agent", `${ws}.json`);
export const agentStateFile = (ws: string) => agentStatePath(metaDir(), ws);


/** A goal as read back from the state file: letters and spaces, bounded (`fixing CI` has capitals). */
const GOAL_TEXT = /^[A-Za-z][A-Za-z ]{0,31}$/;

/** An `action` older than this is a call whose end the hook never saw. */
const ACTION_MAX_MS = 30 * 60_000;

/** A `tooling` marker older than this is a hook that never saw the command end. */
const TOOLING_MAX_MS = 30 * 60_000;

/** `<meta>/agent/<ws>.tooling/`: one empty file per running Bash call that is not a check, named by its tool call id. */
const toolingDir = (meta: string, ws: string) => join(meta, "agent", `${ws}.tooling`);

/** Marks Bash call `id` as running for `ws`; overlapping calls each keep their own mark. */
export function markTooling(meta: string, ws: string, id = ""): void {
  mkdirSync(toolingDir(meta, ws), { recursive: true });
  writeFileSync(join(toolingDir(meta, ws), markerName(id)), "");
}

/** Clears the mark of call `id`, or every mark of `ws` when no id is given. */
export function clearTooling(meta: string, ws: string, id?: string): void {
  rmSync(id === undefined ? toolingDir(meta, ws) : join(toolingDir(meta, ws), markerName(id)), { recursive: true, force: true });
}

/** Whether `ws` has a non-check Bash call running right now. */
export function readTooling(ws: string, now = Date.now()): boolean {
  try {
    const dir = toolingDir(metaDir(), ws);

    return readdirSync(dir).some((f) => now - statSync(join(dir, f)).mtimeMs < TOOLING_MAX_MS);
  } catch {
    return false;
  }
}

/** Whether a Bash `command` is a check run through the queue. */
export const isCheckCommand = (command: string): boolean => /^\s*(?:\w+=\S*\s+)*overbridge\s+check\b/.test(command);

/** A subagent marker older than this is a leak (its Stop never came) and no longer counts as running. */
export const SUBAGENT_MAX_MS = 6 * 3600_000;

/** `<meta>/agent/<ws>.sub/`: one empty file per running subagent, written by the SubagentStart/Stop hooks. */
const subagentDir = (meta: string, ws: string) => join(meta, "agent", `${ws}.sub`);

const markerName = (id: string) => id.replace(/[^A-Za-z0-9_-]/g, "_").slice(0, 100) || "_";

/** Note that subagent `id` started running for `ws`; the marker holds its type, for the usage view's tree. */
export function markSubagent(meta: string, ws: string, id: string, type = "") {
  mkdirSync(subagentDir(meta, ws), { recursive: true });
  writeFileSync(join(subagentDir(meta, ws), markerName(id)), TOOL_NAME.test(type) ? type : "");
}

/** One running subagent: its marker id, type (empty when unknown) and start time. */
export interface RunningSubagent {
  id: string;
  type: string;
  startedMs: number;
}

/** The running subagents of `ws`, oldest first, ignoring leaked markers. */
export function listSubagents(meta: string, ws: string, now = Date.now()): RunningSubagent[] {
  const dir = subagentDir(meta, ws);

  try {
    return readdirSync(dir)
      .flatMap((id) => {
        try {
          const startedMs = statSync(join(dir, id)).mtimeMs;
          const type = readFileSync(join(dir, id), "utf8").trim();

          return now - startedMs < SUBAGENT_MAX_MS ? [{ id, type: TOOL_NAME.test(type) ? type : "", startedMs }] : [];
        } catch {
          // its SubagentStop removed it while we listed
          return [];
        }
      })
      .toSorted((a, b) => a.startedMs - b.startedMs || a.id.localeCompare(b.id));
  } catch {
    return [];
  }
}

/** Note that subagent `id` finished. */
export const clearSubagent = (meta: string, ws: string, id: string) => rmSync(join(subagentDir(meta, ws), markerName(id)), { force: true });

/** Forget every subagent of `ws` (a session started or ended). */
export const clearSubagents = (meta: string, ws: string) => rmSync(subagentDir(meta, ws), { recursive: true, force: true });

/** How many subagents of `ws` are running, ignoring leaked markers. */
export function runningSubagents(meta: string, ws: string, now = Date.now()): number {
  const dir = subagentDir(meta, ws);

  try {
    return readdirSync(dir).filter((f) => {
      try {
        return now - statSync(join(dir, f)).mtimeMs < SUBAGENT_MAX_MS;
      } catch {
        return false; // its SubagentStop removed it while we listed
      }
    }).length;
  } catch {
    return 0;
  }
}

/** A tool name safe to draw in a terminal: no control characters, bounded. */
const TOOL_NAME = /^[\w.:-]{1,64}$/;

export interface AgentRecord {
  state: AgentState;
  /** The SessionEnd reason, recorded with `end` only. */
  reason?: string;
  /** When the state began (ms): the hook keeps it while the same state is rewritten. Older records fall back to `at`. */
  since?: number;
  /** The tool a `waiting` state is blocked on. */
  tool?: string;
  /** What the turn is after (`resolving feedback`), from its prompt. */
  goal?: string;
  /** The tool call running now (`Read`, `checking:lint`). */
  action?: string;
  /** When that call began (ms). */
  actionSince?: number;
  /** Running subagents plus live background shells. */
  agents: number;
}


/** The optional fields of a record: each kept only when it is well formed and not stale. */
function recordDetail(raw: JsonObject, known: AgentState, agents: number, now: number): Omit<AgentRecord, "state" | "reason"> {
  const detail: Omit<AgentRecord, "state" | "reason"> = { agents };
  const began = numberField(raw, "since") ?? numberField(raw, "at");
  const tool = stringField(raw, "tool");
  const goal = stringField(raw, "goal");
  const action = stringField(raw, "action");
  const actionSince = numberField(raw, "actionSince");

  if (began !== undefined) detail.since = began;

  if (tool !== undefined && known === "waiting" && TOOL_NAME.test(tool)) detail.tool = tool;

  if (goal !== undefined && GOAL_TEXT.test(goal)) detail.goal = goal;

  // a call whose end the hook never saw (a denied tool) must not stay on the card
  if (action !== undefined && TOOL_NAME.test(action) && (actionSince === undefined || now - actionSince < ACTION_MAX_MS)) {
    detail.action = action;

    if (actionSince !== undefined) detail.actionSince = actionSince;
  }

  return detail;
}

function parseAgentRecord(raw: JsonValue, ws: string, now: number, alive: (pid: number) => boolean): AgentRecord | undefined {
  if (!isJsonObject(raw)) return undefined;
  const known = AGENT_STATES.find((s) => s === raw.state);

  if (!known) return undefined;
  const at = numberField(raw, "at");
  const subagents = runningSubagents(metaDir(), ws, now);
  const hasSubagents = subagents > 0;
  const liveBg = Array.isArray(raw.bg) ? raw.bg.filter((p) => isJsonNumber(p) && alive(p)).length : 0;

  // a subagent can run for longer than a turn goes without a tool call, so it keeps `busy` alive
  if (at !== undefined && now - at > STALE_MS[known] && !(known === "busy" && hasSubagents)) return undefined;
  const detail = recordDetail(raw, known, subagents + liveBg, now);

  if (known === "done" && (hasSubagents || liveBg > 0)) return { state: "bg", ...detail };
  const reason = stringField(raw, "reason");

  return reason === undefined ? { state: known, ...detail } : { state: known, reason, ...detail };
}

function readAgentRecord(ws: string, now: number, alive: (pid: number) => boolean): AgentRecord | undefined {
  try {
    return parseAgentRecord(parseJson(readFileSync(agentStateFile(ws), "utf8")), ws, now, alive);
  } catch {
    return undefined;
  }
}

/**
 * The state of `ws`, or undefined when there is none, it is stale, or the file is unreadable.
 * `done` reads as `bg` while a background shell recorded with it is alive.
 */
export const readAgentState = (ws: string, now = Date.now(), alive: (pid: number) => boolean = pidAlive): AgentState | undefined =>
  readAgentRecord(ws, now, alive)?.state;

/** `readAgentState` plus the rest of the record, from the same single file read. */
export const readAgentDetail = (ws: string, now = Date.now(), alive: (pid: number) => boolean = pidAlive): AgentRecord | undefined => readAgentRecord(ws, now, alive);

/** Whether `ws`'s session ended and the user closed it on purpose (`endedForGood`). */
export function sessionEndedForGood(ws: string, now = Date.now()): boolean {
  const record = readAgentRecord(ws, now, pidAlive);

  return record?.state === "end" && endedForGood(record.reason);
}

export const glyphFor = (state: AgentState | undefined): string => (state ? GLYPHS[state] : UNKNOWN_GLYPH);

/** When the agent hook last recorded anything for `ws` (ms), however old; undefined when there is no record. */
export function readAgentAt(ws: string): number | undefined {
  try {
    const raw = parseJson(readFileSync(agentStateFile(ws), "utf8"));

    return isJsonObject(raw) ? numberField(raw, "at") : undefined;
  } catch {
    return undefined;
  }
}

/**
 * `<meta>/agent/<ws>.turn.json`: the last turn's receipt, kept by the hook so the sidebar never scans history.
 * `startedAt` is the last prompt, `endedAt` its Stop; `compactedAt` the last compaction.
 */
export interface TurnSummary {
  startedAt?: number;
  endedAt?: number;
  edits?: number;
  errors?: number;
  compactedAt?: number;
}

const TURN_KEYS = ["startedAt", "endedAt", "edits", "errors", "compactedAt"] as const;

/** The turn summary a file holds: its numeric fields, and nothing for anything else. */
function turnFrom(raw: JsonValue): TurnSummary {
  const turn: TurnSummary = {};

  if (!isJsonObject(raw)) return turn;

  for (const key of TURN_KEYS) {
    const value = numberField(raw, key);

    if (value !== undefined) turn[key] = value;
  }

  return turn;
}

export const turnPath = (meta: string, ws: string) => join(meta, "agent", `${ws}.turn.json`);

/** Tools whose successful call counts as an edit. */
const EDIT_TOOLS: readonly string[] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

/** What `event` does to the turn summary: undefined for the many events (most tool calls) that leave it alone, so they cost no I/O. */
function turnChange(event: string, tool: string | undefined, source: string | undefined, now: number): ((t: TurnSummary) => TurnSummary) | "reset" | undefined {
  switch (event) {
    case "SessionStart":
      return source === "resume" || source === "compact" ? undefined : "reset";
    case "UserPromptSubmit":
      return (t) => {
        const next: TurnSummary = {};

        if (t.compactedAt !== undefined) next.compactedAt = t.compactedAt;
        next.startedAt = now;
        next.edits = 0;
        next.errors = 0;

        return next;
      };

    case "PostToolUse":
      return tool !== undefined && EDIT_TOOLS.includes(tool) ? (t) => ({ ...t, edits: (t.edits ?? 0) + 1 }) : undefined;
    case "PostToolUseFailure":
      return (t) => ({ ...t, errors: (t.errors ?? 0) + 1 });
    case "Stop":
      return (t) => ({ ...t, endedAt: now });
    case "PreCompact":
      return (t) => ({ ...t, compactedAt: now });
    default:
      return undefined;
  }
}

/** The hook event a turn summary reacts to, with the tool and session source it carried. */
interface TurnHook {
  event: string;
  tool?: string;
  source?: string;
}

/** Apply `event` to `ws`'s turn summary. Best effort: a parallel hook may lose a count. */
export function recordTurn(meta: string, ws: string, hook: TurnHook, now = Date.now()) {
  const change = turnChange(hook.event, hook.tool, hook.source, now);

  if (!change) return;
  const file = turnPath(meta, ws);

  if (change === "reset") return rmSync(file, { force: true });
  let old: TurnSummary = {};

  try {
    old = turnFrom(parseJson(readFileSync(file, "utf8")));
  } catch {
    // none yet, or unreadable: start fresh
  }

  mkdirSync(join(meta, "agent"), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;

  try {
    writeFileSync(tmp, JSON.stringify(change(old)));
    renameSync(tmp, file);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }
}
