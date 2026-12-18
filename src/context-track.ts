import { isJsonObject, isJsonString, numberField, objectField, parseJson, type JsonObject, type JsonValue } from "./json";

/**
 * Where a turn's context growth came from, read from Claude's transcript. The agent hook runs it over the lines a turn
 * appended and history keeps one `context` record per turn. The hook imports this file, so it imports `json.ts` only.
 *
 * Context size is what the model read for a call (fresh, cached and cache-written input). A tool call has a `before`
 * (the size of the call that asked for it) and an `after` (the size of the next call, which has its result), and
 * `added`: the growth between them minus the model's own output and the loads below, shared out by result size when
 * calls ran in parallel. A load is context the harness pulled in beside a result: a nested CLAUDE.md or rule, the
 * startup instructions, the skill list. Its size is an estimate from its text, since the transcript has no count.
 */

/** What a load is: startup memory files, a memory or rule pulled in by reading a folder, and the other harness additions. */
const LoadKind = { Memory: "memory", Nested: "nested", Skills: "skills", Mcp: "mcp", Agents: "agents", Hook: "hook", Session: "session" } as const;

type LoadKind = (typeof LoadKind)[keyof typeof LoadKind];

/** One tool call's place in the context. */
export interface ContextCall {
  id: string;
  tool?: string;
  /** Context size of the call that asked for it. */
  before: number;
  /** Context size of the next call, which has the result in it. Absent when no call followed. */
  after?: number;
  /** Tokens its result added, an estimate once loads and parallel calls are taken out. Absent with no `after`. */
  added?: number;
}

/** Context a harness addition put in, with the source it came from. */
interface ContextLoad {
  kind: LoadKind;
  /** The file (shortened to `~/…`) or the name of the addition. */
  src: string;
  /** Estimated tokens. */
  tokens: number;
  /** The call whose result it arrived beside, absent for one that came with the prompt or the session. */
  call?: string;
}

/** What one turn's transcript lines did to the context. */
export interface TurnContext {
  /** Context size before the turn (the previous turn's end); absent when it is not known. */
  start?: number;
  /** Context size after the turn's last call and its reply. */
  end: number;
  /** `end - start`: negative when a compaction shrank it. */
  added?: number;
  calls: ContextCall[];
  loads: ContextLoad[];
}

/** The most calls and loads one record keeps. */
const MAX_CALLS = 400;
const MAX_LOADS = 100;
const MAX_SRC = 160;

/** Tools whose result a nested memory file arrives beside: the ones that touch a path. */
const FILE_TOOLS = ["Read", "Edit", "Write", "MultiEdit", "NotebookEdit", "Glob", "Grep"];

/** Characters as an approximate token count (about 3.5 characters a token, rounded up). */
const estimateTokens = (chars: number) => Math.ceil(chars / 3.5);

interface Msg {
  ctx: number;
  out: number;
  tools: { id: string; name: string }[];
  /** Characters of each tool result, by call id. */
  results: Map<string, number>;
  /** Whether a tool result has come since this message. */
  sawResult: boolean;
  loads: Omit<ContextLoad, "call">[];
  /** Loads that arrived before any result: not tied to a call, but part of the growth. */
  early: Omit<ContextLoad, "call">[];
}

const sizeOf = (v: JsonValue | undefined): number => (v === undefined ? 0 : isJsonString(v) ? v.length : JSON.stringify(v).length);

const shorten = (path: string, home: string | undefined) => {
  const p = home && path.startsWith(`${home}/`) ? `~${path.slice(home.length)}` : path;

  return p.length > MAX_SRC ? `…${p.slice(-MAX_SRC)}` : p;
};

/** The loads one attachment line stands for; none for the kinds that are not context additions. */
function loadsOf(att: JsonObject, home: string | undefined): Omit<ContextLoad, "call">[] {
  const make = (kind: LoadKind, src: string, chars: number) => ({ kind, src, tokens: estimateTokens(chars) });

  switch (att.type) {
    case "instructions": {
      const files = Array.isArray(att.files) ? att.files : [];

      return files.flatMap((f) => (isJsonObject(f) && isJsonString(f.path) ? [make(LoadKind.Memory, shorten(f.path, home), sizeOf(f.content))] : []));
    }

    case "nested_memory": {
      const path = isJsonString(att.path) ? att.path : undefined;
      const body = isJsonObject(att.content) ? att.content.content : att.content;

      return path ? [make(LoadKind.Nested, shorten(path, home), sizeOf(body))] : [];
    }

    case "skill_listing":
      return [make(LoadKind.Skills, "skill listing", sizeOf(att.content))];
    case "mcp_instructions_delta":
      return [make(LoadKind.Mcp, "mcp instructions", sizeOf(att))];
    case "agent_listing_delta":
      return [make(LoadKind.Agents, "agent listing", sizeOf(att))];
    case "session_context":
      return [make(LoadKind.Session, "session context", sizeOf(att.context))];
    case "hook_additional_context":
      return [make(LoadKind.Hook, `hook ${isJsonString(att.hookName) ? att.hookName.slice(0, 40) : "context"}`, sizeOf(att.content))];
    default:
      return [];
  }
}

const isToolResult = (b: JsonValue): b is JsonObject => isJsonObject(b) && b.type === "tool_result";

export interface ContextOptions {
  /** The context size the previous turn ended on, for `start`. */
  prev?: number | undefined;
  /** The home directory, shortened to `~` in a load's source. */
  home?: string | undefined;
}

/**
 * Fold transcript text (JSONL) into one turn's context. A streamed message is written several times with the same id,
 * so the last usage per id counts and its tool calls are joined. Subagent lines, synthetic messages and messages with no
 * usage (the REPL's own) are not calls of their own: a tool call they carry belongs to the call before. Undefined when
 * the text has no main-thread call.
 */
export function parseContext(text: string, { prev, home }: ContextOptions = {}): TurnContext | undefined {
  const { msgs, free } = readMessages(text, home);
  const final = msgs[msgs.length - 1];

  if (!final) return undefined;
  const { calls, loads } = callsAndLoads(msgs, free);

  const end = final.ctx + final.out;
  const turn: TurnContext = { end, calls: calls.slice(0, MAX_CALLS), loads: loads.slice(0, MAX_LOADS) };

  if (prev !== undefined) {
    turn.start = prev;
    turn.added = end - prev;
  }

  return turn;
}

type FreeLoad = Omit<ContextLoad, "call">;

interface Messages {
  msgs: Msg[];
  /** Loads that came with the prompt or the session, before any tool result. */
  free: FreeLoad[];
}

const tryParse = (line: string): JsonValue | undefined => {
  try {
    return parseJson(line);
  } catch {
    return undefined;
  }
};

/** The main-thread messages in `text` (JSONL), and the loads that came before any of them. */
function readMessages(text: string, home: string | undefined): Messages {
  const found: Messages = { msgs: [], free: [] };
  const byId = new Map<string, Msg>();

  for (const line of text.split("\n")) {
    if (!/"type":"(assistant|user|attachment)"/.test(line)) continue;
    const raw = tryParse(line);

    if (!isJsonObject(raw) || raw.isSidechain === true) continue;
    const last = found.msgs[found.msgs.length - 1];

    if (raw.type === "assistant") foldAssistant(raw, found.msgs, byId);
    else if (raw.type === "user") foldUser(raw, last);
    else foldAttachment(raw, last, found.free, home);
  }

  return found;
}

const toolsOf = (message: JsonObject) => (Array.isArray(message.content) ? message.content : []).flatMap((b) => (isJsonObject(b) && b.type === "tool_use" && isJsonString(b.id) ? [{ id: b.id, name: isJsonString(b.name) ? b.name : "" }] : []));

const addTools = (msg: Msg, tools: Msg["tools"]) => msg.tools.push(...tools.filter((t) => !msg.tools.some((x) => x.id === t.id)));

function foldAssistant(raw: JsonObject, msgs: Msg[], byId: Map<string, Msg>) {
  const last = msgs[msgs.length - 1];
  const message = objectField(raw, "message");
  const usage = message && objectField(message, "usage");

  if (!message || !usage || message.model === "<synthetic>") return;
  const ctx = (numberField(usage, "input_tokens") ?? 0) + (numberField(usage, "cache_creation_input_tokens") ?? 0) + (numberField(usage, "cache_read_input_tokens") ?? 0);
  const tools = toolsOf(message);
  let msg = isJsonString(message.id) ? byId.get(message.id) : undefined;

  // no usage: the call's own bookkeeping line, whose tools belong to the message before it
  if (ctx === 0) {
    if (last) addTools(last, tools);

    return;
  }

  if (!msg) {
    msg = { ctx, out: 0, tools: [], results: new Map(), sawResult: false, loads: [], early: [] };
    msgs.push(msg);

    if (isJsonString(message.id)) byId.set(message.id, msg);
  }

  msg.ctx = ctx;
  msg.out = numberField(usage, "output_tokens") ?? 0;
  addTools(msg, tools);
}

function foldUser(raw: JsonObject, last: Msg | undefined) {
  const content = objectField(raw, "message")?.content;
  const results = Array.isArray(content) ? content.filter(isToolResult) : [];

  if (!last) return;

  if (results.length) {
    last.sawResult = true;

    for (const r of results) if (isJsonString(r.tool_use_id)) last.results.set(r.tool_use_id, sizeOf(r.content));
  } else last.sawResult = false;
}

function foldAttachment(raw: JsonObject, last: Msg | undefined, free: FreeLoad[], home: string | undefined) {
  const att = objectField(raw, "attachment");
  const loads = att ? loadsOf(att, home) : [];

  (last ? (last.sawResult ? last.loads : last.early) : free).push(...loads);
}

interface CallsAndLoads {
  calls: ContextCall[];
  loads: ContextLoad[];
}

/** What each message added to the context, split over its tool calls by the size of their results, and the loads placed on their calls. */
function callsAndLoads(msgs: readonly Msg[], free: readonly FreeLoad[]): CallsAndLoads {
  const calls: ContextCall[] = [];
  const loads: ContextLoad[] = free.map((l) => ({ ...l }));

  msgs.forEach((m, i) => {
    const next = msgs[i + 1];
    const target = m.tools.find((t) => FILE_TOOLS.includes(t.name)) ?? m.tools[0];

    for (const l of m.loads) loads.push(target ? { ...l, call: target.id } : { ...l });

    for (const l of m.early) loads.push({ ...l });

    calls.push(...callsOf(m, next));
  });

  return { calls, loads };
}

function callsOf(m: Msg, next: Msg | undefined): ContextCall[] {
  if (!m.tools.length) return [];
  const loaded = [...m.loads, ...m.early].reduce((s, l) => s + l.tokens, 0);
  const grown = next ? next.ctx - m.ctx - m.out : undefined;
  const weights = m.tools.map((t) => m.results.get(t.id) ?? 0);
  const total = weights.reduce((s, w) => s + w, 0);
  const result = grown === undefined ? undefined : Math.max(0, grown - loaded);

  return m.tools.map((t, j) => {
    const call: ContextCall = { id: t.id, before: m.ctx };

    if (t.name) call.tool = t.name;

    if (next) call.after = next.ctx;

    if (result !== undefined) call.added = Math.round(total > 0 ? (result * weights[j]!) / total : result / m.tools.length);

    return call;
  });
}
