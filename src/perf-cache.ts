import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { WindowView } from "./history-report";
import type { IdleWorkspace } from "./idle-workspaces";
import { isJsonObject, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import { metaDir } from "./paths";

/**
 * The perf tab's views of the history (every window, by workspace and by repo, with the aggregates), computed by the server
 * (`ob_history_native::refresh_perf`) and written to `<meta>/perf.json`. A pane only reads the file.
 */

export interface PerfViews {
  /** Epoch ms when the views were computed. */
  at: number;
  windows: Record<string, WindowView>;
  /** Claims with no turn in `perf.idle-days` days: icebox candidates. */
  idle: IdleWorkspace[];
  idleDays: number;
}

const perfCacheFile = () => join(metaDir(), "perf.json");

/**
 * A window holds its workspace and repo summaries, the dashboard and the commands; the summaries themselves are trusted, as
 * `writePerfCache` alone writes the file. A file from before the dashboard and commands views lacks them: compute instead.
 */
const hasArrays = (value: JsonObject, keys: readonly string[]): boolean => keys.every((key) => Array.isArray(value[key]));

const hasObjects = (value: JsonObject, keys: readonly string[]): boolean => keys.every((key) => isJsonObject(value[key]));

const isWindowView = (value: JsonObject): value is JsonObject & WindowView =>
  hasArrays(value, ["workspaces", "repos", "commands", "prs", "stages", "reclaims", "denials", "errors", "reviews", "usage"]) &&
  hasObjects(value, ["dashboard", "pressure", "limits"]) &&
  isJsonObject(value.dashboard) &&
  numberField(value.dashboard, "blockedMs") !== undefined &&
  hasObjects(value.dashboard, ["cost", "human"]);

/** The idle rows of a cache file; an odd row is dropped. */
function decodeIdle(list: JsonValue[]): IdleWorkspace[] {
  return list.flatMap((row): IdleWorkspace[] => {
    const ws = isJsonObject(row) ? stringField(row, "ws") : undefined;
    const idleDays = isJsonObject(row) ? numberField(row, "idleDays") : undefined;

    if (!isJsonObject(row) || ws === undefined || idleDays === undefined) return [];
    const out: IdleWorkspace = { ws, idleDays };
    const last = numberField(row, "lastTurnAt");

    if (last !== undefined) out.lastTurnAt = last;

    return [out];
  });
}

/** The views in a parsed cache file, or undefined when it is not one. */
function decodePerfViews(value: JsonValue): PerfViews | undefined {
  if (!isJsonObject(value)) return undefined;
  const at = numberField(value, "at");
  const windows = objectField(value, "windows");

  if (at === undefined || !windows || !Array.isArray(value.idle)) return undefined;
  const idle = decodeIdle(value.idle);

  const views: Record<string, WindowView> = {};

  for (const [label, view] of Object.entries(windows)) {
    if (!isJsonObject(view) || !isWindowView(view)) return undefined;
    views[label] = view;
  }

  return { at, windows: views, idle, idleDays: numberField(value, "idleDays") ?? 7 };
}

/** The cache file, or undefined when it is missing or not a valid one. */
export function readPerfCache(file = perfCacheFile()): PerfViews | undefined {
  try {
    return decodePerfViews(parseJson(readFileSync(file, "utf8")));
  } catch {
    // missing or half written: compute instead
    return undefined;
  }
}

/** The views a pane shows: the cache file, or none until the server has built one. */
export function loadPerf(): PerfViews {
  return readPerfCache() ?? { at: 0, windows: {}, idle: [], idleDays: 7 };
}

