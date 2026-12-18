/**
 * What each edit of the agent changed, for the diff buttons that show one edit alone. The agent hook calls `recordEdit` after
 * an Edit, Write or MultiEdit: the tool's own `structuredPatch` becomes a unified diff of that call, kept in
 * `<meta>/diff-panel/<ws>.edits.jsonl` under the call's id. The hook imports this, so it imports node builtins, `json.ts` and
 * `paths.ts` only.
 */
import { appendFileSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { isAbsolute, join, relative } from "node:path";
import { isJsonObject, isJsonString, numberField, parseJson, stringField, type JsonObject, type JsonValue } from "./json";
import { wsDir } from "./paths";

const EDIT_TOOLS: readonly string[] = ["Edit", "Write", "MultiEdit"];

/** Past this size the file is cut to its newest half, so it never grows without end. */
export const EDITS_MAX_BYTES = 1_000_000;

export interface EditRecord {
  id: string;
  /** Absolute path of the edited file. */
  path: string;
  /** Unified diff of this call alone. */
  patch: string;
}

export const editsPath = (meta: string, ws: string) => join(meta, "diff-panel", `${ws}.edits.jsonl`);

/** The hunks of a `structuredPatch` as unified diff text under `rel`; undefined when there is nothing to show. */
export function patchText(rel: string, created: boolean, hunks: readonly JsonValue[], content?: string): string | undefined {
  const body: string[] = [];

  for (const hunk of hunks) {
    if (!isJsonObject(hunk) || !Array.isArray(hunk.lines)) continue;

    const [oldStart, oldLines, newStart, newLines] = ["oldStart", "oldLines", "newStart", "newLines"].map((k) => numberField(hunk, k));

    if (oldStart === undefined || oldLines === undefined || newStart === undefined || newLines === undefined) continue;

    body.push(`@@ -${oldStart},${oldLines} +${newStart},${newLines} @@`, ...hunk.lines.filter(isJsonString));
  }

  // a Write that created the file has no hunks: the whole content is the change
  if (!body.length && created && content !== undefined && content !== "") {
    const lines = content.replace(/\n$/, "").split("\n");

    body.push(`@@ -0,0 +1,${lines.length} @@`, ...lines.map((l) => `+${l}`));
  }

  if (!body.length) return undefined;

  return [`diff --git a/${rel} b/${rel}`, ...(created ? ["new file mode 100644", "--- /dev/null"] : [`--- a/${rel}`]), `+++ b/${rel}`, ...body, ""].join("\n");
}

/** The record for one finished edit call, or undefined for a call that is not an edit or changed nothing. */
export function editRecord(ws: string, tool: string | undefined, id: string | undefined, input: JsonObject | undefined, response: JsonValue | undefined): EditRecord | undefined {
  if (!tool || !EDIT_TOOLS.includes(tool) || !id || !isJsonObject(response)) return undefined;

  const path = stringField(response, "filePath") ?? stringField(input ?? {}, "file_path");

  if (!path || !isAbsolute(path)) return undefined;

  const inside = relative(wsDir(ws), path);
  const rel = inside.startsWith("..") ? path.replace(/^\/+/, "") : inside;
  const hunks = Array.isArray(response.structuredPatch) ? response.structuredPatch : [];
  const patch = patchText(rel, stringField(response, "type") === "create", hunks, stringField(response, "content"));

  return patch ? { id, path, patch } : undefined;
}

/** Keep the newest half of `text`'s lines. */
const newestHalf = (text: string) => {
  const lines = text.split("\n").filter(Boolean);

  return `${lines.slice(Math.floor(lines.length / 2)).join("\n")}\n`;
};

/** The fields of a finished tool call that decide whether it was an edit. */
export interface EditCall {
  tool?: string | undefined;
  id?: string | undefined;
  input?: JsonObject | undefined;
  response?: JsonValue | undefined;
}

export function recordEdit(meta: string, ws: string, call: EditCall) {
  const record = editRecord(ws, call.tool, call.id, call.input, call.response);

  if (!record) return;

  const file = editsPath(meta, ws);

  mkdirSync(join(meta, "diff-panel"), { recursive: true, mode: 0o700 });
  // a created file's whole content is kept, so only the owner reads it
  appendFileSync(file, `${JSON.stringify(record)}\n`, { mode: 0o600 });

  try {
    if (statSync(file).size > EDITS_MAX_BYTES) {
      const tmp = `${file}.${process.pid}.tmp`;

      try {
        writeFileSync(tmp, newestHalf(readFileSync(file, "utf8")), { mode: 0o600 });
        renameSync(tmp, file);
      } catch (e) {
        rmSync(tmp, { force: true });
        throw e;
      }
    }
  } catch {
    // the cut is best effort: the next edit tries again
  }
}

/** The edit recorded under `id`, newest wins; undefined when it was never recorded or has been cut. */
export function readEdit(meta: string, ws: string, id: string): EditRecord | undefined {
  try {
    const lines = readFileSync(editsPath(meta, ws), "utf8").split("\n");

    for (let i = lines.length - 1; i >= 0; i--) {
      if (!lines[i]) continue;

      const raw = parseJson(lines[i]!);

      if (isJsonObject(raw) && raw.id === id) {
        const path = stringField(raw, "path");
        const patch = stringField(raw, "patch");

        return path && patch ? { id, path, patch } : undefined;
      }
    }
  } catch {
    // unreadable: no edit
  }

  return undefined;
}
