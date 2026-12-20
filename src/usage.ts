import { isJsonObject, isJsonString, type JsonObject, type JsonValue, numberField, objectField, parseJson } from "./json";

/**
 * Token usage from Claude's transcripts. The agent hook reads the lines a turn appended and history keeps one
 * `usage` record per turn. The hook imports this file, so it imports node builtins and `json.ts` only.
 */

/** Token counts, summed over some API calls. */
export interface TokenTotals {
  /** Uncached input tokens. */
  input: number;
  output: number;
  /** Input tokens written to the prompt cache. */
  cacheCreate: number;
  /** The part of `cacheCreate` written with the one-hour lifetime. */
  cacheCreate1h: number;
  cacheRead: number;
  /** Output tokens spent thinking (a part of `output`). */
  thinking: number;
  /** API calls (distinct assistant messages). */
  calls: number;
  webSearch: number;
  webFetch: number;
}

export const emptyTokens = (): TokenTotals => ({ input: 0, output: 0, cacheCreate: 0, cacheCreate1h: 0, cacheRead: 0, thinking: 0, calls: 0, webSearch: 0, webFetch: 0 });

const TOKEN_KEYS = ["input", "output", "cacheCreate", "cacheCreate1h", "cacheRead", "thinking", "calls", "webSearch", "webFetch"] as const satisfies readonly (keyof TokenTotals)[];

/** Add `t`'s token counts into `into`; any other field of either is left alone. */
export function addTokens(into: TokenTotals, t: Partial<TokenTotals>): TokenTotals {
  for (const k of TOKEN_KEYS) into[k] += t[k] ?? 0;

  return into;
}

/** Every input token the model read for a call: fresh, cached and cache writes. */
export const contextOf = (t: Pick<TokenTotals, "input" | "cacheCreate" | "cacheRead">) => t.input + t.cacheCreate + t.cacheRead;

/** Share of input tokens served from the cache, 0..1; undefined when there was no input. */
export function cacheHitRate(t: Pick<TokenTotals, "input" | "cacheCreate" | "cacheRead">): number | undefined {
  const all = contextOf(t);

  return all > 0 ? t.cacheRead / all : undefined;
}

/** What one turn's new transcript lines add up to. */
export interface TurnUsage extends TokenTotals {
  /** Calls by model name. */
  models: Record<string, number>;
  /** Context size of the main thread's last call, and its largest. Subagent calls (sidechains) have their own context and are left out. */
  lastContext: number;
  peakContext: number;
  /** Calls made by subagents, a part of `calls`. */
  sidechainCalls: number;
  /** The totals per model (calls included), so a turn that used two models can be priced. Absent on records from before it was kept. */
  byModel?: Record<string, TokenTotals>;
  /** Compactions that happened in these transcript lines, in order. */
  compactions?: CompactionNote[];
  session?: string;
}

/** A compaction the transcript records: what triggered it and the context size either side of it. */
interface CompactionNote {
  /** `auto` or `manual`, as Claude records it. */
  trigger?: string;
  /** Context tokens before the compaction (Claude's `preTokens`). */
  before?: number;
  /** Context size of the first main-thread call after it. */
  after?: number;
}

/** One API call as the transcript has it. */
interface Call {
  usage: JsonObject;
  model: string;
  side: boolean;
  session?: string;
}

const count = (o: JsonObject, key: string) => numberField(o, key) ?? 0;

const countIn = (o: JsonObject | undefined, key: string) => (o ? count(o, key) : 0);

/** One call's usage object as token totals. */
function callTokens(usage: JsonObject): TokenTotals {
  const server = objectField(usage, "server_tool_use");

  return {
    input: count(usage, "input_tokens"),
    output: count(usage, "output_tokens"),
    cacheCreate: count(usage, "cache_creation_input_tokens"),
    cacheCreate1h: countIn(objectField(usage, "cache_creation"), "ephemeral_1h_input_tokens"),
    cacheRead: count(usage, "cache_read_input_tokens"),
    thinking: countIn(objectField(usage, "output_tokens_details"), "thinking_tokens"),
    calls: 1,
    webSearch: countIn(server, "web_search_requests"),
    webFetch: countIn(server, "web_fetch_requests"),
  };
}

function tryParse(line: string): JsonValue | undefined {
  try {
    return parseJson(line);
  } catch {
    return undefined;
  }
}

/** The compaction a `compact_boundary` line records, or undefined for any other line. */
function boundaryNote(raw: JsonValue): CompactionNote | undefined {
  if (!isJsonObject(raw) || raw.subtype !== "compact_boundary") return undefined;
  const meta = objectField(raw, "compactMetadata");
  const note: CompactionNote = {};
  const before = meta ? numberField(meta, "preTokens") : undefined;

  if (meta && isJsonString(meta.trigger)) note.trigger = meta.trigger;

  if (before !== undefined) note.before = before;

  return note;
}

/** The API call an assistant line records, under its message id (`anonymous` names one without an id); undefined for any other line. */
function assistantCall(raw: JsonValue, anonymous: () => string): { id: string; call: Call } | undefined {
  if (!isJsonObject(raw) || raw.type !== "assistant") return undefined;
  const message = objectField(raw, "message");
  const usage = message && objectField(message, "usage");

  if (!message || !usage || !isJsonString(message.model) || message.model === "<synthetic>") return undefined;
  const id = isJsonString(message.id) ? message.id : anonymous();
  const call: Call = { usage, model: message.model, side: raw.isSidechain === true };

  if (isJsonString(raw.sessionId)) call.session = raw.sessionId;

  return { id, call };
}

/** The calls in transcript text, the last line per message id, and the compactions with the context size after each. */
interface ReadCalls {
  byId: Map<string, Call>;
  compactions: CompactionNote[];
}

function readCalls(text: string): ReadCalls {
  const byId = new Map<string, Call>();
  const compactions: CompactionNote[] = [];
  let waiting: CompactionNote | undefined;
  let n = 0;

  for (const line of text.split("\n")) {
    const boundary = line.includes("compact_boundary");

    if (!boundary && !line.includes('"usage"')) continue;
    const raw = tryParse(line);

    if (raw === undefined) continue;
    const note = boundary ? boundaryNote(raw) : undefined;

    if (note) {
      compactions.push(note);
      waiting = note;
      continue;
    }

    const found = assistantCall(raw, () => `#${n++}`);

    if (!found) continue;
    byId.set(found.id, found.call);

    // the first main-thread call after a compaction shows how small it made the context
    if (waiting && !found.call.side) {
      waiting.after = contextOf(callTokens(found.call.usage));
      waiting = undefined;
    }
  }

  return { byId, compactions };
}

/**
 * Fold transcript text (JSONL) into usage. A streamed message is written several times with the same id, so the last
 * line per id counts once. Synthetic messages and lines that are not assistant messages are skipped. Undefined when
 * nothing in `text` carries usage.
 */
export function parseUsage(text: string): TurnUsage | undefined {
  const { byId, compactions } = readCalls(text);

  if (!byId.size && !compactions.length) return undefined;
  const total: TurnUsage = { ...emptyTokens(), models: {}, lastContext: 0, peakContext: 0, sidechainCalls: 0 };
  const byModel: Record<string, TokenTotals> = {};

  if (compactions.length) total.compactions = compactions;

  for (const { usage, model, side, session } of byId.values()) {
    const calls = callTokens(usage);

    addTokens(total, calls);
    addTokens((byModel[model] ??= emptyTokens()), calls);
    total.models[model] = (total.models[model] ?? 0) + 1;

    if (session) total.session = session;

    if (side) {
      total.sidechainCalls++;
      continue;
    }

    total.lastContext = contextOf(calls);
    total.peakContext = Math.max(total.peakContext, total.lastContext);
  }

  if (byId.size) total.byModel = byModel;

  return total;
}
