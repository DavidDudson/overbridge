import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { isJsonNumber, isJsonObject, numberField, parseJson, stringField, type JsonObject, type JsonValue } from "./json";
import { metaDir } from "./paths";
import { pidAlive } from "./proc";

/**
 * What a workspace's agent is doing. `empty` is a session just started or cleared: no conversation to lose. `bg` is never recorded: it is `done` read while background
 * tasks recorded at the end of the turn are still running.
 */
const AGENT_STATES = ["empty", "idle", "busy", "done", "bg", "waiting", "end"] as const;

type AgentState = (typeof AGENT_STATES)[number];


/**
 * Whether a session that ended for `reason` was closed on purpose, so its workspace can go. Quitting tmux or
 * rebooting also ends every session (reason `other`), and those workspaces resume when the session is relaunched.
 */
/**
 * A recorded state older than this is dropped. `busy` is refreshed by every tool call, so a
 * stale one means the agent died mid-turn; most states are dropped after a day. `end` never goes stale: an ended
 * workspace with unsaved work keeps its mark until the work is pushed or thrown away.
 */
const STALE_MS: Record<AgentState, number> = {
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
const agentStatePath = (meta: string, ws: string) => join(meta, "agent", `${ws}.json`);
const agentStateFile = (ws: string) => agentStatePath(metaDir(), ws);

/** A goal as read back from the state file: letters and spaces, bounded (`fixing CI` has capitals). */
const GOAL_TEXT = /^[A-Za-z][A-Za-z ]{0,31}$/;

/** An `action` older than this is a call whose end the hook never saw. */
const ACTION_MAX_MS = 30 * 60_000;

/** A subagent marker older than this is a leak (its Stop never came) and no longer counts as running. */
const SUBAGENT_MAX_MS = 6 * 3600_000;

/** `<meta>/agent/<ws>.sub/`: one empty file per running subagent, written by the SubagentStart/Stop hooks. */
const subagentDir = (meta: string, ws: string) => join(meta, "agent", `${ws}.sub`);

/** How many subagents of `ws` are running, ignoring leaked markers. */
function runningSubagents(meta: string, ws: string, now = Date.now()): number {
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
/** `readAgentState` plus the rest of the record, from the same single file read. */
export const readAgentDetail = (ws: string, now = Date.now(), alive: (pid: number) => boolean = pidAlive): AgentRecord | undefined => readAgentRecord(ws, now, alive);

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

export const turnPath = (meta: string, ws: string) => join(meta, "agent", `${ws}.turn.json`);
