import { mkdirSync, readFileSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { closeTurn, snapshotTurn } from "./turn-snapshot";
import { actionOf, goalOf } from "./status-goal";
import { type AgentState, agentStatePath, clearTooling, isCheckCommand, markTooling, TOOL_NAME, CONTINUING_END_REASONS, clearSubagent, clearSubagents, markSubagent, readAgentState, recordTurn } from "./agent-state";
import { AgentKind } from "./agent-kind";
import { ASK_TOOL_REASON, endedOnQuestion, readTail } from "./ask-rule";
import { agyContinue, fromAgy, type HookReply } from "./agy-hook";
import { backgroundShells } from "./bg-tasks";
import { isJsonObject, type JsonObject, numberField, parseJson, stringField } from "./json";
import { enrichCall } from "./bash-pattern";
import { recordHumanInput } from "./human-input";
import { failureDenial, recordDenial } from "./denial";
import { claudeRecord, type HookPayload, type HistoryStore, historyStore, type SubagentRecord as HistorySubagent } from "./history";
import { envVar, metaDir, ORCHESTRATION_ENV, root, selfCommand, silenceLegacyWarnings } from "./paths";
import { parseContext } from "./context-track";
import { parseUsage, readTranscriptTail, rememberContext, takeTranscript, type TakenTranscript } from "./usage";
import { hookWorkspace, NO_TIMER, recordHookTiming, startHookTimer, type HookTimer } from "./hook-timing";
import type { HookOutcome } from "./history";
import { recordOrigin } from "./request-origin";
import { recordWatchTurn } from "./watch-turn";
import { isNotFoundError, missingRead, scopeFor } from "./missing-path";
import { cdHookAdvice, hookAdvice } from "./read-nudge";
import { hookChainAdvice } from "./repl-chain-nudge";
import { shellView } from "./shell-view";
import { ghWrites } from "./gh-writes";
import { recordEdit } from "./edit-patches";
import { clearSeen, zeroCommentsAdvice } from "./zero-comments-nudge";

/** `server-net.ts` loads node:http and node:crypto (about 15 ms), and most hook calls never reach the server: import it only where it is called. */
const serverNet = () => import("./server-net");
/**
 * Claude Code hook that records what a workspace's agent is doing, for the sidebar glyphs.
 * Registered in every workspace's .claude/settings.json for several events and run on every
 * tool call, so it imports almost nothing, never loads the CLI, and never blocks or fails.
 */

/** Hook event → state. Events not listed leave the state alone. */
export const EVENT_STATE = {
  SessionStart: "idle",
  UserPromptSubmit: "busy",
  // the card shows the call that is running, so a call starting is as busy as one ending
  PreToolUse: "busy",
  PostToolUse: "busy",
  // a denied or failed tool never reaches PostToolUse; the turn carries on, so a prompt on it is over
  PostToolUseFailure: "busy",
  Notification: "waiting",
  PermissionRequest: "waiting",
  Stop: "done",
  SessionEnd: "end",
} satisfies Record<string, AgentState>;

const EVENT_STATES: ReadonlyMap<string, AgentState> = new Map(Object.entries(EVENT_STATE));

/** What a Notification hook payload says about why it fired. */
export interface NotificationInfo {
  type?: string | undefined;
  message?: string | undefined;
}

/** The JSON Claude writes to a hook's stdin: the fields this hook reads. */
type HookInput = HookPayload & {
  source?: string;
  reason?: string;
  trigger?: string;
  stop_hook_active?: boolean;
  notification_type?: string;
  message?: string;
  agent_id?: string;
  prompt?: string;
  tool_use_id?: string;
  /** `PostToolUseFailure`: why the call failed, and whether the user interrupted it. */
  error?: string;
  is_interrupt?: boolean;
  /** `PostToolUse`: what a Bash command printed (`stdout`), or an edit's result (`filePath`, `structuredPatch`). */
  tool_response?: { stdout?: string } & JsonObject;
};

/** Context a `PostToolUse` or `PostToolUseFailure` hook adds after the call: advice, never a block. */
export interface HookContext {
  hookSpecificOutput: { hookEventName: "PostToolUse" | "PostToolUseFailure"; additionalContext: string };
}

/**
 * The state a hook event records, given the session's current state. A session just started or cleared is
 * `empty`, and Claude's later idle notification must not turn that into `waiting`: nobody is being waited on.
 * A session ended by `/clear` or `/resume` records nothing, because the next SessionStart follows at once.
 * A Notification records `waiting` only when it blocks on the user (`isBlockingNotification`); the idle reminder and the like record nothing.
 */
export function nextState(
  event: string,
  source: string | undefined,
  current: AgentState | undefined,
  endReason?: string,
  note?: NotificationInfo,
): AgentState | undefined {
  if (event === "SessionStart") return source === "resume" || source === "compact" ? "idle" : "empty";

  if (event === "SessionEnd" && endReason !== undefined && CONTINUING_END_REASONS.includes(endReason)) {
    return undefined;
  }

  if (event === "Notification") return current === "empty" || !isBlockingNotification(note) ? undefined : "waiting";

  // a tool starting while another waits on the user must not hide the prompt; its PostToolUse (or the answer) ends the wait
  if (event === "PreToolUse" && current === "waiting") return undefined;

  return EVENT_STATES.get(event);
}

/** Notification types that block Claude until the user answers. Others (idle prompt, auth success) are news, not a wait. */
export const BLOCKING_NOTIFICATIONS: readonly string[] = ["permission_prompt", "elicitation_dialog"];

/** Claude's idle reminder, sent about a minute after a turn ends: nothing is waiting on the user. */
const IDLE_MESSAGE = /waiting for your input/i;

/** Whether a notification means Claude is blocked on the user. A Claude too old to send a type is judged by its message. */
export function isBlockingNotification(note: NotificationInfo | undefined): boolean {
  if (note?.type !== undefined) return BLOCKING_NOTIFICATIONS.includes(note.type);

  return !(note?.message !== undefined && IDLE_MESSAGE.test(note.message));
}

/** Permission prompts name their tool only in the message. */
export const waitingTool = (input: { tool_name?: string; message?: string }): string | undefined =>
  [input.tool_name, /permission to use (\S+?)\.?$/i.exec(input.message ?? "")?.[1]].find((t) => t !== undefined && TOOL_NAME.test(t));

/** Told to a session that stopped right after an automatic compaction. */
export const COMPACT_RESTART_REASON =
  "Context was auto-compacted. Continue the task you were working on from where you left off; do not start over or wait for the user.";

/** A compaction marker older than this is ignored: the agent stopped for some other reason. */
export const COMPACT_MARKER_MS = 15 * 60_000;

const compactMarker = (metaDir: string, ws: string) => join(metaDir, "agent", `${ws}.compact`);

/** Note that `ws` just auto-compacted. */
export function markCompact(metaDir: string, ws: string, now = Date.now()) {
  mkdirSync(join(metaDir, "agent"), { recursive: true });
  writeFileSync(compactMarker(metaDir, ws), String(now));
}

/** Forget a compaction marker: the agent carried on by itself. */
export const clearCompact = (metaDir: string, ws: string) => rmSync(compactMarker(metaDir, ws), { force: true });

/**
 * Whether the agent has stopped straight after an automatic compaction, without doing anything since.
 * Consumes the marker, so a session is restarted once per compaction and cannot loop.
 */
export function takeCompactRestart(metaDir: string, ws: string, now = Date.now()): boolean {
  let at: number;

  try {
    at = Number(readFileSync(compactMarker(metaDir, ws), "utf8"));
  } catch {
    return false;
  }

  clearCompact(metaDir, ws);

  return now - at < COMPACT_MARKER_MS;
}

/** An unchanged state is not rewritten more often than this. */
const REWRITE_MS = 2_000;

/** The title/PR cache is refreshed when older than this. */
export const REFRESH_AFTER_MS = 60_000;

/** A second refresh is not started within this window of the last start. */
const REFRESH_LOCK_MS = 30_000;

const ageMs = (path: string, now: number): number => {
  try {
    return now - statSync(path).mtimeMs;
  } catch {
    return Infinity;
  }
};

interface HookRecord {
  state: AgentState;
  at: number;
  since: number;
  tool?: string;
  goal?: string;
  action?: string;
  actionSince?: number;
  bg?: number[];
  reason?: string;
}

/** What a hook event changes about the card's goal and action: a string sets it, `null` clears it, absent keeps it. */
export interface Activity {
  goal?: string | null;
  action?: string | null;
}

/** States that keep the goal and the running call across a rewrite; any other state ends them. */
const KEEPS_ACTIVITY: ReadonlySet<AgentState> = new Set<AgentState>(["busy", "waiting"]);

/** What `event` says about the goal and the running call: a prompt sets the goal it states and clears the call, a tool starting sets the call, one ending clears it. */
export function activityFor(event: string, input: { prompt?: string | undefined; tool_name?: string | undefined; tool_input?: JsonObject | undefined }): Activity {
  switch (event) {
    case "UserPromptSubmit":
      return { goal: goalOf(input.prompt) ?? null, action: null };
    case "PreToolUse": {
      const command = stringField(input.tool_input ?? {}, "command");
      const skill = stringField(input.tool_input ?? {}, "skill");

      return { action: actionOf(input.tool_name, { command, skill, isCheck: command !== undefined && isCheckCommand(command) }) ?? null };
    }

    case "PostToolUse":
    case "PostToolUseFailure":
      return { action: null };
    default:
      return {};
  }
}

/** Record `state` for `ws` unless it is the same state, with the same goal and call, written moments ago. */
export function recordState(metaDir: string, ws: string, state: AgentState, now = Date.now(), bg: number[] = [], endReason?: string, tool?: string, activity: Activity = {}) {
  const file = agentStatePath(metaDir, ws);
  let since = now;
  let sameState = false;
  let oldAt = 0;
  let oldBg = false;
  let oldGoal: string | undefined;
  let oldAction: string | undefined;
  let oldActionSince: number | undefined;

  try {
    const old = parseJson(readFileSync(file, "utf8"));

    if (isJsonObject(old)) {
      oldGoal = stringField(old, "goal");
      oldAction = stringField(old, "action");
      oldActionSince = numberField(old, "actionSince");

      if (old.state === state) {
        sameState = true;
        oldAt = numberField(old, "at") ?? 0;
        since = numberField(old, "since") ?? oldAt ?? now;
        oldBg = Array.isArray(old.bg) && old.bg.length > 0;
      }
    }
  } catch {
    // none yet, or unreadable: write it
  }

  const keeps = KEEPS_ACTIVITY.has(state);
  const goal = activity.goal === undefined ? (keeps ? oldGoal : undefined) : (activity.goal ?? undefined);
  const action = activity.action === undefined ? (keeps ? oldAction : undefined) : (activity.action ?? undefined);
  const actionSince = activity.action === undefined ? (keeps && action ? oldActionSince : undefined) : action ? now : undefined;

  // a call that starts is a new call even when it is the same tool, so it restarts the call timer
  const newCall = activity.action !== undefined && activity.action !== null;

  if (sameState && bg.length === 0 && !oldBg && !newCall && now - oldAt < REWRITE_MS && goal === oldGoal && action === oldAction) return;

  mkdirSync(join(metaDir, "agent"), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  const record: HookRecord = { state, at: now, since };

  if (tool) record.tool = tool;

  if (goal) record.goal = goal;

  if (action) {
    record.action = action;

    if (actionSince !== undefined) record.actionSince = actionSince;
  }

  if (bg.length) record.bg = bg;

  if (endReason !== undefined) record.reason = endReason;

  try {
    writeFileSync(tmp, JSON.stringify(record));
    renameSync(tmp, file);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }
}

/** Whether the turn in the transcript at `path` ended on a plain-text question; an unreadable transcript never blocks a Stop. */
const askedInText = (path: string): boolean => {
  try {
    return endedOnQuestion(readTail(path));
  } catch {
    return false;
  }
};

/** Whether the top-panel cache file for `ws` is old enough to refresh. */
export const cacheStale = (metaDir: string, ws: string, now = Date.now()): boolean => ageMs(join(metaDir, "top", `${ws}.json`), now) >= REFRESH_AFTER_MS;

/**
 * True when the top-panel cache for `ws` is stale and nobody started a refresh recently.
 * Claims the refresh by touching a lock file, so concurrent hooks start one. The fallback for when no server answers.
 */
export function claimRefresh(metaDir: string, ws: string, now = Date.now()): boolean {
  const dir = join(metaDir, "top");

  if (!cacheStale(metaDir, ws, now)) return false;
  const lock = join(dir, `${ws}.refresh`);

  if (ageMs(lock, now) < REFRESH_LOCK_MS) return false;
  mkdirSync(dir, { recursive: true });
  writeFileSync(lock, "");
  utimesSync(lock, now / 1000, now / 1000);

  return true;
}

function startRefresh(ws: string) {
  const [cmd, ...args] = selfCommand();
  Bun.spawn({ cmd: [cmd!, ...args, "top", "refresh", "--ws", ws], cwd: homedir(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
}

/** Append the event to `ws`'s history. A history fault never reaches the agent or the state recording. */
export function recordHistory(ws: string, input: HookPayload, store: HistoryStore = historyStore(), now = Date.now(), meta: string = metaDir()) {
  try {
    const record = claudeRecord(input, now);

    if (record) {
      enrichCall(record, input, () => scopeFor(ws, input.cwd));
      store.append(ws, record);
    }
  } catch {
    // history is best effort
  }

  let taken: TakenTranscript | undefined;

  try {
    // what the turn cost in tokens, read from the transcript lines it appended; written right after the Stop
    if (input.hook_event_name === "Stop" && input.transcript_path) {
      taken = takeTranscript(meta, ws, input.transcript_path);
      const usage = taken && parseUsage(taken.text);

      if (usage) store.append(ws, { kind: "usage", at: now, ...usage });
    }
  } catch {
    // tokens are best effort too
  }

  try {
    // where the turn's context growth came from, per tool call and per load source, from the same lines
    if (input.hook_event_name === "Stop" && input.transcript_path && taken) {
      const context = parseContext(taken.text, { prev: taken.carry, home: homedir() });

      if (context) {
        store.append(ws, { kind: "context", at: now, ...context });
        rememberContext(meta, ws, input.transcript_path, context.end);
      }
    }
  } catch {
    // context is best effort too
  }

  try {
    // what a subagent cost, from its own transcript, written right after its SubagentStop
    if (input.hook_event_name === "SubagentStop" && input.agent_id && input.agent_transcript_path) {
      const usage = parseUsage(readTranscriptTail(input.agent_transcript_path));

      if (usage) {
        const record: HistorySubagent = { kind: "subagent", at: now, agent: input.agent_id.slice(0, 80), usage };

        if (input.agent_type) record.atype = input.agent_type.slice(0, 80);
        store.append(ws, record);
      }
    }
  } catch {
    // subagent tokens are best effort too
  }
}

/** Entry point for `overbridge hook`: the hook payload is JSON on stdin. Always exits 0. agy reads a JSON answer from every hook, so it always gets one. */
export async function hookMain(source: AgentKind = AgentKind.Claude): Promise<number> {
  const timer = startHookTimer("hook");
  let reply: HookReply | HookContext | undefined;
  let outcome: HookOutcome = "ok";

  try {
    const raw = await timer.run("stdin", async () => parseJson(await Bun.stdin.text()));
    // SAFETY: Claude's payload is read field by field with optional types, and every reader tolerates a missing or odd field
    const claude = raw as HookInput;
    const input = source === AgentKind.Agy ? fromAgy(raw) : claude;
    timer.payload(input.hook_event_name, input.tool_name);
    reply = await recordHook(input, source, timer);

    if (reply && "decision" in reply) outcome = "block";
  } catch {
    // a status hook must never get in the way of the agent
    outcome = "error";
  }

  if (reply || source === AgentKind.Agy) console.log(JSON.stringify(reply ?? {}));

  recordHookTiming(hookWorkspace(), timer.finish(outcome));

  return 0;
}

/**
 * Record one hook payload (in Claude's shape: agy's goes through `fromAgy` first) for the sidebar, the turn
 * receipt and history. Returns the answer to print, if any: a Stop it blocks, in `source`'s format. The agy guard
 * calls this for PreToolUse too, since one agy hook entry must give the single decision.
 */
export async function recordHook(input: HookInput, source: AgentKind, timer: HookTimer = NO_TIMER): Promise<HookReply | HookContext | undefined> {
  let advice: HookContext | undefined;

  try {
    silenceLegacyWarnings();
    const workspace = envVar("NAME");
    // an orchestration tab has no top panel, so it records state but never refreshes a top cache
    const ws = workspace || process.env[ORCHESTRATION_ENV];

    if (!ws) return undefined;
    const meta = join(root(), ".overbridge");
    const event = input.hook_event_name ?? "";

    if (event === "PreCompact" && input.trigger === "auto") markCompact(meta, ws);
    else if (event === "UserPromptSubmit" || event === "PostToolUse") clearCompact(meta, ws);
    else if (event === "Stop" && !input.stop_hook_active && takeCompactRestart(meta, ws)) {
      // stopped right after an auto-compact: block the stop so the agent carries on
      recordState(meta, ws, "busy");

      return source === AgentKind.Agy ? agyContinue(COMPACT_RESTART_REASON) : { decision: "block", reason: COMPACT_RESTART_REASON };
    }

    // a turn that ends on a plain-text question gives the sidebar no `waiting`: send the agent back to ask with the tool, once
    if (event === "Stop" && workspace && source === AgentKind.Claude && !input.stop_hook_active && input.transcript_path && askedInText(input.transcript_path)) {
      recordState(meta, ws, "busy");

      return { decision: "block", reason: ASK_TOOL_REASON };
    }

    // after the compact restart above: a Stop the hook blocks does not end the turn
    timer.run("history", () => recordHistory(ws, input));

    // a call the classifier, a permission rule or the user refused arrives as a failure
    if (event === "PostToolUseFailure") {
      const denial = failureDenial(input);

      if (denial) recordDenial(ws, denial);
    }

    try {
      // a Read of a file that is not there: say where it probably is. Claude only: agy has no such channel. `OVERBRIDGE_NO_MISSING_HINT` turns it off
      if (event === "PostToolUseFailure" && source === AgentKind.Claude && workspace && !process.env.OVERBRIDGE_NO_MISSING_HINT && isNotFoundError(input.error)) {
        const missing = missingRead(input.tool_name, input.tool_input, () => scopeFor(ws, input.cwd));

        if (missing) advice = { hookSpecificOutput: { hookEventName: "PostToolUseFailure", additionalContext: missing.hint } };
      }
    } catch {
      // best effort: no hint
    }

    try {
      // the sidebar says `tooling` while a Bash command other than a check runs
      if (event === "PreToolUse") {
        const command = stringField(input.tool_input ?? {}, "command");

        if (input.tool_name === "Bash" && command !== undefined && !isCheckCommand(command)) markTooling(meta, ws, input.tool_use_id);
      } else if (["UserPromptSubmit", "Stop", "SessionEnd"].includes(event)) clearTooling(meta, ws);
      else if (["PostToolUse", "PostToolUseFailure"].includes(event) && input.tool_name === "Bash") clearTooling(meta, ws, input.tool_use_id ?? "");
    } catch {
      // best effort
    }

    try {
      recordTurn(meta, ws, event, input.tool_name, input.source);
    } catch {
      // the receipt is best effort
    }

    try {
      // where the last-turn diff starts from; every prompt restarts it, since an interrupted turn fires no Stop to tell a new one apart
      if (event === "UserPromptSubmit") snapshotTurn(meta, ws, Date.now(), undefined, input.prompt);
      // where the turn ended, so its panel diffs start to end even after a later turn
      else if (event === "Stop" && !input.stop_hook_active) closeTurn(meta, ws);
    } catch {
      // best effort: without it the turn view says no turn was recorded
    }

    try {
      // what each edit changed, so a diff button can show that edit alone
      if (event === "PostToolUse" && workspace) recordEdit(meta, ws, input.tool_name, input.tool_use_id, input.tool_input, input.tool_response);
    } catch {
      // best effort: the button then falls back to the file in its turn
    }

    try {
      // a gh write or a push changes what `overbridge gh` cached: tell the server, which drops it (the cache would age out anyway, this is quicker)
      const command = event === "PostToolUse" && input.tool_name === "Bash" ? stringField(input.tool_input ?? {}, "command") : undefined;
      const wrote = command === undefined ? undefined : ghWrites(command);

      if (wrote && workspace) await timer.run("server", async () => (await serverNet()).call("POST", `/gh/invalidate?ws=${encodeURIComponent(workspace)}${wrote.numbers.length ? `&numbers=${wrote.numbers.join(",")}` : ""}`, { timeoutMs: 800 }));
    } catch {
      // best effort: the entry ages out
    }

    try {
      // a Bash command that only read part of a file: point to Read (or `rg -C`), after the call. Claude only: agy has no such channel
      const command = event === "PostToolUse" && source === AgentKind.Claude && input.tool_name === "Bash" ? stringField(input.tool_input ?? {}, "command") : undefined;

      if (command !== undefined) {
        const view = shellView(command);
        const text = isCheckCommand(command) ? cdHookAdvice(view) : hookAdvice(view, input.tool_response?.stdout ?? "", meta, ws);

        if (text) advice = { hookSpecificOutput: { hookEventName: "PostToolUse", additionalContext: text } };
      }
    } catch {
      // best effort: no advice
    }

    try {
      // a REPL call that makes ~30 Bash calls: point to the bulk native tools, once per call. Claude only: agy has no such channel
      if (source === AgentKind.Claude && workspace) {
        const text = hookChainAdvice(event, input.tool_name, meta, ws);

        if (text) advice = { hookSpecificOutput: { hookEventName: "PostToolUse", additionalContext: advice ? `${advice.hookSpecificOutput.additionalContext}\n${text}` : text } };
      }
    } catch {
      // best effort: no advice
    }

    try {
      // zero-comments mode: an edit that adds comments or docs gets advice, once per file per turn. Claude only: agy has no such channel
      if (event === "UserPromptSubmit" && workspace) clearSeen(meta, ws);

      if (event === "PostToolUse" && workspace && source === AgentKind.Claude) {
        const text = zeroCommentsAdvice(meta, ws, input.tool_name, input.tool_use_id, input.tool_input, input.tool_response);

        if (text) advice = { hookSpecificOutput: { hookEventName: "PostToolUse", additionalContext: advice ? `${advice.hookSpecificOutput.additionalContext}\n${text}` : text } };
      }
    } catch {
      // best effort: no advice
    }

    try {
      // whether the watch started this turn, for the @prs panel's workspace column
      if (event === "UserPromptSubmit" && workspace) recordWatchTurn(meta, ws, input.prompt);
    } catch {
      // best effort: without it the panel reads the turn as the user's
    }

    try {
      // what the person typed, kept locally for the Stats tab's human view
      if (event === "UserPromptSubmit" && workspace && source === AgentKind.Claude) timer.run("human", () => recordHumanInput(meta, ws, input.prompt, input.session_id));
    } catch {
      // best effort: the view lacks one wording
    }

    try {
      // where this turn came from, for a request to say whether outside text may have steered it
      if (workspace && (event === "UserPromptSubmit" || event === "SessionStart" || event === "PostToolUse")) {
        recordOrigin(meta, ws, event, { prompt: input.prompt, session_id: input.session_id, tool_name: input.tool_name, command: stringField(input.tool_input ?? {}, "command"), source: input.source });
      }
    } catch {
      // best effort: without it a request reads as tainted
    }

    try {
      // a compaction or resume keeps the session, and so its subagents; no id means no marker to tell apart
      const continuing = event === "SessionStart" ? input.source === "resume" || input.source === "compact" : input.reason !== undefined && CONTINUING_END_REASONS.includes(input.reason);

      if (event === "SubagentStart" && input.agent_id) markSubagent(meta, ws, input.agent_id, input.agent_type);
      else if (event === "SubagentStop" && input.agent_id) clearSubagent(meta, ws, input.agent_id);
      else if ((event === "SessionStart" || event === "SessionEnd") && !continuing) clearSubagents(meta, ws);
    } catch {
      // subagent bookkeeping is best effort: it must not cost the state record below
    }

    const state = nextState(event, input.source, event === "Notification" || event === "PreToolUse" ? readAgentState(ws) : undefined, input.reason, {
      type: input.notification_type,
      message: input.message,
    });

    if (state) timer.run("state", () => recordState(meta, ws, state, Date.now(), state === "done" ? backgroundShells() : [], state === "end" ? input.reason : undefined, state === "waiting" ? waitingTool(input) : undefined, activityFor(event, input)));

    // the server decides whether a refresh is due; with none answering the hook refreshes on its own
    if (workspace && cacheStale(meta, workspace) && !(await timer.run("refresh", async () => (await serverNet()).notifyRefresh(workspace))) && claimRefresh(meta, workspace)) startRefresh(workspace);
  } catch {
    // a status hook must never get in the way of the agent
  }

  return advice;
}
