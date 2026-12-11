import { mkdirSync, readFileSync, renameSync, statSync, writeFileSync, openSync, readSync, closeSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString, numberField, objectField, parseJson, type JsonObject } from "./json";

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
export interface CompactionNote {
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

/**
 * Fold transcript text (JSONL) into usage. A streamed message is written several times with the same id, so the last
 * line per id counts once. Synthetic messages and lines that are not assistant messages are skipped. Undefined when
 * nothing in `text` carries usage.
 */
export function parseUsage(text: string): TurnUsage | undefined {
  const byId = new Map<string, Call>();
  const compactions: CompactionNote[] = [];
  let waiting: CompactionNote | undefined;
  let n = 0;

  for (const line of text.split("\n")) {
    const boundary = line.includes("compact_boundary");

    if (!boundary && !line.includes('"usage"')) continue;
    let raw;

    try {
      raw = parseJson(line);
    } catch {
      continue;
    }

    if (boundary && isJsonObject(raw) && raw.subtype === "compact_boundary") {
      const meta = objectField(raw, "compactMetadata");
      const note: CompactionNote = {};

      if (meta && isJsonString(meta.trigger)) note.trigger = meta.trigger;

      if (meta && numberField(meta, "preTokens") !== undefined) note.before = numberField(meta, "preTokens")!;
      compactions.push(note);
      waiting = note;
      continue;
    }

    if (!isJsonObject(raw) || raw.type !== "assistant") continue;
    const message = objectField(raw, "message");
    const usage = message && objectField(message, "usage");

    if (!message || !usage || !isJsonString(message.model) || message.model === "<synthetic>") continue;
    const id = isJsonString(message.id) ? message.id : `#${n++}`;
    const entry: Call = { usage, model: message.model, side: raw.isSidechain === true };

    if (isJsonString(raw.sessionId)) entry.session = raw.sessionId;
    byId.set(id, entry);

    // the first main-thread call after a compaction shows how small it made the context
    if (waiting && !entry.side) {
      waiting.after = count(usage, "input_tokens") + count(usage, "cache_creation_input_tokens") + count(usage, "cache_read_input_tokens");
      waiting = undefined;
    }
  }

  if (!byId.size && !compactions.length) return undefined;
  const total: TurnUsage = { ...emptyTokens(), models: {}, lastContext: 0, peakContext: 0, sidechainCalls: 0 };
  const byModel: Record<string, TokenTotals> = {};

  if (compactions.length) total.compactions = compactions;

  for (const { usage, model, side, session } of byId.values()) {
    const input = count(usage, "input_tokens");
    const output = count(usage, "output_tokens");
    const create = count(usage, "cache_creation_input_tokens");
    const read = count(usage, "cache_read_input_tokens");
    const details = objectField(usage, "output_tokens_details");
    const creation = objectField(usage, "cache_creation");
    const server = objectField(usage, "server_tool_use");

    const calls = {
      input,
      output,
      cacheCreate: create,
      cacheCreate1h: creation ? (numberField(creation, "ephemeral_1h_input_tokens") ?? 0) : 0,
      cacheRead: read,
      thinking: details ? (numberField(details, "thinking_tokens") ?? 0) : 0,
      calls: 1,
      webSearch: server ? (numberField(server, "web_search_requests") ?? 0) : 0,
      webFetch: server ? (numberField(server, "web_fetch_requests") ?? 0) : 0,
    };

    addTokens(total, calls);
    addTokens((byModel[model] ??= emptyTokens()), calls);
    total.models[model] = (total.models[model] ?? 0) + 1;

    if (session) total.session = session;

    if (side) {
      total.sidechainCalls++;
      continue;
    }

    total.lastContext = input + create + read;
    total.peakContext = Math.max(total.peakContext, total.lastContext);
  }

  if (byId.size) total.byModel = byModel;

  return total;
}

/** The newest `MAX_READ_BYTES` of a transcript file as whole lines. */
export function readTranscriptTail(path: string): string {
  const size = statSync(path).size;
  const from = Math.max(0, size - MAX_READ_BYTES);
  const chunk = readRange(path, from, size);

  return from > 0 ? chunk.slice(chunk.indexOf("\n") + 1) : chunk;
}

/** Where the hook remembers how far into a transcript it has read. */
const offsetFile = (metaDir: string, ws: string) => join(metaDir, "usage", `${ws.replace(/[^\w@.-]/g, "_")}.json`);

/** A transcript this small with no saved offset is a new session, read whole; a larger one is earlier history, skipped. */
const FRESH_TRANSCRIPT_BYTES = 256 * 1024;

/** The most one Stop reads: the newest part of an unread transcript. */
const MAX_READ_BYTES = 8 * 1024 * 1024;

function readRange(path: string, from: number, to: number): string {
  const fd = openSync(path, "r");

  try {
    const buf = Buffer.alloc(to - from);
    readSync(fd, buf, 0, buf.length, from);

    return buf.toString("utf8");
  } finally {
    closeSync(fd);
  }
}

/** Transcript lines read since the last call, and the context size the previous turn ended on (`rememberContext`), when known. */
export interface TakenTranscript {
  text: string;
  carry?: number;
}

/**
 * The transcript lines appended since the last call for `ws`, and the offset moves past them. A transcript that is new to `ws`
 * (another session) or shorter than the offset (rewritten) is read from the start only when it is small (a fresh session);
 * a large one is earlier history, so the offset jumps to its end and nothing is returned. One read is at most
 * `MAX_READ_BYTES`, the newest part. Only whole lines are read.
 */
export function takeTranscript(metaDir: string, ws: string, transcript: string): TakenTranscript | undefined {
  const file = offsetFile(metaDir, ws);
  let offset = 0;
  let carry: number | undefined;

  try {
    const saved = parseJson(readFileSync(file, "utf8"));

    if (isJsonObject(saved) && saved.path === transcript) {
      offset = numberField(saved, "offset") ?? 0;
      carry = numberField(saved, "ctx");
    }
  } catch {
    // none yet
  }

  const size = statSync(transcript).size;
  let seen = true;

  if (size < offset) {
    offset = 0;
    seen = false;
    carry = undefined;
  }

  const skipped = (!seen || offset === 0) && size > FRESH_TRANSCRIPT_BYTES;

  if (!seen || offset === 0) offset = skipped ? size : 0;
  const from = Math.max(offset, size - MAX_READ_BYTES);
  const chunk = readRange(transcript, from, size);
  // a read that starts inside a line drops that partial line
  const start = from > offset ? chunk.indexOf("\n") + 1 : 0;
  const whole = chunk.lastIndexOf("\n") + 1;

  if (whole === 0 && !skipped) return undefined;
  mkdirSync(join(metaDir, "usage"), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  const kept: JsonObject = { path: transcript, offset: from + Buffer.byteLength(chunk.slice(0, whole)) };

  // a skipped transcript is earlier history: its end context says nothing about the turn after it
  if (carry !== undefined && !skipped) kept.ctx = carry;
  writeFileSync(tmp, JSON.stringify(kept));
  renameSync(tmp, file);

  if (whole <= start) return undefined;
  const taken: TakenTranscript = { text: chunk.slice(start, whole) };

  if (carry !== undefined && !skipped) taken.carry = carry;

  return taken;
}

/** The usage in the lines `takeTranscript` returns. */
export function takeUsage(metaDir: string, ws: string, transcript: string): TurnUsage | undefined {
  const taken = takeTranscript(metaDir, ws, transcript);

  return taken ? parseUsage(taken.text) : undefined;
}

/** Remember the context size a turn ended on, which the next `takeTranscript` returns as `carry`. A no-op before the first read of a transcript. */
export function rememberContext(metaDir: string, ws: string, transcript: string, end: number): void {
  const file = offsetFile(metaDir, ws);
  let saved;

  try {
    saved = parseJson(readFileSync(file, "utf8"));
  } catch {
    return;
  }

  if (!isJsonObject(saved) || saved.path !== transcript) return;
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify({ ...saved, ctx: end }));
  renameSync(tmp, file);
}
