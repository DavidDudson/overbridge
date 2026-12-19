/**
 * What each edit of the agent changed, for the diff buttons that show one edit alone. The agent hook calls `recordEdit` after
 * an Edit, Write or MultiEdit: the tool's own `structuredPatch` becomes a unified diff of that call, kept in
 * `<meta>/diff-panel/<ws>.edits.jsonl` under the call's id. The hook imports this, so it imports node builtins, `json.ts` and
 * `paths.ts` only.
 */
import { isAbsolute, relative } from "node:path";
import { isJsonObject, isJsonString, numberField, stringField, type JsonObject, type JsonValue } from "./json";
import { wsDir } from "./paths";

const EDIT_TOOLS: readonly string[] = ["Edit", "Write", "MultiEdit"];

export interface EditRecord {
  id: string;
  /** Absolute path of the edited file. */
  path: string;
  /** Unified diff of this call alone. */
  patch: string;
}

/** The hunks of a `structuredPatch` as unified diff text under `rel`; undefined when there is nothing to show. */
function patchText(rel: string, created: boolean, hunks: readonly JsonValue[], content?: string): string | undefined {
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
