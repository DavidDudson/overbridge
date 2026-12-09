import { appendFileSync, mkdirSync, readdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString, numberField, parseJson } from "./json";
import { redactOutput } from "./request-redact";
import { isWatchPrompt } from "./watch-turn";

/**
 * The wording of every message a person sent an agent, kept locally for the Stats tab's human view. One JSON line per
 * prompt in `<meta>/human-input/<ws>.jsonl` (0600). The agent hook writes it on `UserPromptSubmit`, so this imports node
 * builtins, `json.ts`, `request-redact.ts` (no imports) and `watch-turn.ts` only. Secrets are blanked before storing (`redactOutput`: private keys, known token shapes, URL credentials, bearer values, `*_TOKEN=...`). Text never leaves the machine: it is not in history, `perf.json` or the stats export.
 * Retention: each text is cut to `MAX_TEXT_CHARS`, and a workspace's file keeps its newest `KEEP_BYTES` once it passes `MAX_BYTES`.
 * `OVERBRIDGE_NO_HUMAN_TEXT` stores nothing.
 */

export interface HumanInput {
  /** Epoch ms. */
  at: number;
  ws: string;
  /** The prompt's whole length; `text` may be cut. */
  chars: number;
  text: string;
  session?: string;
}

export const MAX_TEXT_CHARS = 8000;
export const MAX_BYTES = 1_000_000;
export const KEEP_BYTES = 500_000;

export const humanInputDir = (meta: string): string => join(meta, "human-input");

const safe = (ws: string): string => ws.replace(/[^A-Za-z0-9._@-]/g, "_");

export const humanInputFile = (meta: string, ws: string): string => join(humanInputDir(meta), `${safe(ws)}.jsonl`);

/** The newest lines of `text` that fit in `bytes`, starting on a line boundary. */
export function newestLines(text: string, bytes: number): string {
  if (Buffer.byteLength(text) <= bytes) return text;
  const lines = text.split("\n").filter(Boolean);
  const kept: string[] = [];
  let size = 0;

  for (let i = lines.length - 1; i >= 0; i--) {
    size += Buffer.byteLength(lines[i]!) + 1;

    if (size > bytes) break;
    kept.unshift(lines[i]!);
  }

  return kept.length ? kept.join("\n") + "\n" : "";
}

/** Keep a workspace's file within the cap: once past `MAX_BYTES`, rewrite it with its newest `KEEP_BYTES`. */
export function trimHumanInput(path: string, max = MAX_BYTES, keep = KEEP_BYTES): boolean {
  if (statSync(path).size <= max) return false;
  const tmp = `${path}.${process.pid}.tmp`;

  writeFileSync(tmp, newestLines(readFileSync(path, "utf8"), keep), { mode: 0o600 });
  renameSync(tmp, path);

  return true;
}

/** On a `UserPromptSubmit`: keep what the person typed. Not a prompt the watch typed, and nothing when text storage is off. */
export function recordHumanInput(meta: string, ws: string, prompt: string | undefined, sessionId?: string, at = Date.now()): boolean {
  if (!prompt || process.env.OVERBRIDGE_NO_HUMAN_TEXT || isWatchPrompt(prompt)) return false;
  const path = humanInputFile(meta, ws);
  const row: HumanInput = { at, ws, chars: prompt.length, text: redactOutput(prompt).slice(0, MAX_TEXT_CHARS) };

  if (sessionId) row.session = sessionId.slice(0, 80);
  mkdirSync(humanInputDir(meta), { recursive: true, mode: 0o700 });
  appendFileSync(path, JSON.stringify(row) + "\n", { mode: 0o600 });
  trimHumanInput(path);

  return true;
}

/** One stored line as a row, or undefined for a line that is not one. */
export function parseHumanInput(line: string): HumanInput | undefined {
  let v: ReturnType<typeof parseJson>;

  try {
    v = parseJson(line);
  } catch {
    return undefined;
  }

  if (!isJsonObject(v) || !isJsonString(v.text) || !isJsonString(v.ws)) return undefined;
  const at = numberField(v, "at");

  if (at === undefined) return undefined;
  const row: HumanInput = { at, ws: v.ws, chars: numberField(v, "chars") ?? v.text.length, text: v.text };

  if (isJsonString(v.session)) row.session = v.session;

  return row;
}

/** Every stored prompt at or after `since`, newest first. A missing folder is no prompts. */
export function readHumanInputs(meta: string, since = 0): HumanInput[] {
  let files: string[];

  try {
    files = readdirSync(humanInputDir(meta)).filter((f) => f.endsWith(".jsonl"));
  } catch {
    return [];
  }

  const rows: HumanInput[] = [];

  for (const f of files) {
    try {
      for (const line of readFileSync(join(humanInputDir(meta), f), "utf8").split("\n")) {
        const row = line ? parseHumanInput(line) : undefined;

        if (row && row.at >= since) rows.push(row);
      }
    } catch {
      // an unreadable file is skipped: the view shows the rest
    }
  }

  return rows.sort((a, b) => b.at - a.at);
}

/** The rows whose text or workspace contains `query` (case-insensitive); all of them for an empty query. */
export function searchHumanInputs(rows: readonly HumanInput[], query: string): HumanInput[] {
  const q = query.trim().toLowerCase();

  return q ? rows.filter((r) => r.text.toLowerCase().includes(q) || r.ws.toLowerCase().includes(q)) : [...rows];
}
