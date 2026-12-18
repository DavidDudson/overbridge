/**
 * Zero-comments mode's after-the-call nudge: an Edit, Write or MultiEdit that adds comments or touches README/docs gets
 * advice, never a block. The mode is a marker file that scaffold writes (`zeroCommentsMarker`), so the hook never loads config.
 * Each file is nudged once per turn (`<meta>/agent/<ws>.zero-comments.seen.json`, cleared by the next prompt). The hook runs
 * this, so it imports `comment-detect.ts`, `edit-patches.ts`, `json.ts` and node builtins only.
 */
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { addedComments } from "./comment-detect";
import { editRecord } from "./edit-patches";
import { isJsonString, type JsonObject, type JsonValue, parseJson } from "./json";

export const zeroCommentsMarker = (meta: string, ws: string) => join(meta, "agent", `${ws}.zero-comments`);

const seenPath = (meta: string, ws: string) => join(meta, "agent", `${ws}.zero-comments.seen.json`);

const readSeen = (meta: string, ws: string): string[] => {
  try {
    const raw = parseJson(readFileSync(seenPath(meta, ws), "utf8"));

    return Array.isArray(raw) ? raw.filter(isJsonString) : [];
  } catch {
    return [];
  }
};

/** A new turn nudges again. */
export const clearSeen = (meta: string, ws: string) => rmSync(seenPath(meta, ws), { force: true });

/** One finished tool call, as the hook saw it. */
interface EditCall {
  tool: string | undefined;
  id: string | undefined;
  input: JsonObject | undefined;
  response: JsonValue | undefined;
}

/** The advice for one finished edit call, or undefined: mode off, not an edit, nothing to say, or the file already nudged this turn. */
export function zeroCommentsAdvice(meta: string, ws: string, call: EditCall): string | undefined {
  if (!existsSync(zeroCommentsMarker(meta, ws))) return undefined;

  const record = editRecord(ws, call.tool, call.id, call.input, call.response);

  if (!record) return undefined;

  const added = addedComments(record.path, record.patch);

  if (!added.comments.length && !added.docs) return undefined;

  const seen = readSeen(meta, ws);

  if (seen.includes(record.path)) return undefined;
  writeFileSync(seenPath(meta, ws), JSON.stringify([...seen, record.path]));

  const first = added.comments[0];
  const parts: string[] = [];

  if (first) parts.push(`${added.comments.length} added comment line${added.comments.length === 1 ? "" : "s"} (from line ${first.line})`);

  if (added.docs) parts.push("a README or docs change");

  const what = parts.join(" and ");

  return `Zero-comments mode: this edit to ${record.path} has ${what}. Remove ${added.comments.length ? "the comments" : "it"} unless the code they describe is deleted; the end-of-work step offers comments worth keeping. Licence headers and generated files are exempt.`;
}
