import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { parseArgs } from "node:util";
import { type HistoryRecord, type HistoryStore, historyStore } from "./history";
import { buildExport } from "./stats-export";
import { lastTurnAt } from "./idle-workspaces";
import { rootPerf } from "./perf-deps";
import type { PriceTable } from "./prices";
import { defaultViewDeps } from "./perf-deps";
import { defaultLinkSources, readSnapshot, snapshotLinks, type WorkspaceLinks } from "./stats-links";
import { readState } from "./state";
import type { Series } from "./usage-stats";
import type { WorkingHours } from "./working-hours";
import { overbridgeVersion } from "./version";
import { OverbridgeError } from "./util";
import { defaultExportPath, ExportMode, readExportStatus, statusAfterSuccess, writeExportStatus } from "./export-status";

export const STATS_USAGE = "usage: overbridge stats export [--ws name] [--hours n] [--out path|-] [--offline] [--full-commands]";

export interface StatsDeps {
  store: HistoryStore;
  /** The links of `ws`: read fresh while the workspace exists, else its last snapshot. */
  links: (ws: string, offline: boolean) => WorkspaceLinks | undefined;
  now: () => number;
  /** The root config's prices, the queue's `max-parallel` and the idle threshold, as `perf-deps` reads them. */
  prices?: PriceTable | undefined;
  maxParallel?: number | undefined;
  /** The usage series source (`src/usage-stats.ts`); none leaves the `usage` and `machine` lines out. */
  usage?: { series: () => Series; gapMs: number; workingHours?: WorkingHours | undefined } | undefined;
  /** The engine's error records (`<meta>/engine-errors`); none leaves the `error` lines out. */
  errors?: (() => HistoryRecord[]) | undefined;
  idleDays?: number;
  /** Whether `ws` still holds a claim: only a live workspace can be an icebox candidate. */
  claimed?: (ws: string) => boolean;
  /** Write a file by rename; `undefined` path means stdout. */
  emit: (path: string | undefined, text: string) => void;
  generator: string;
}

export function defaultStatsDeps(): StatsDeps {
  return {
    store: historyStore(),
    links: (ws, offline) => {
      try {
        if (readState().workspaces[ws]) return snapshotLinks(ws, offline ? { ...defaultLinkSources(), run: undefined } : defaultLinkSources());
      } catch {
        // an unreadable state or a failed `gh` falls back to what was kept
      }

      return readSnapshot(ws);
    },
    now: Date.now,
    ...(() => {
      const root = rootPerf();
      const view = defaultViewDeps();

      return { prices: root.prices, idleDays: root.idleDays, maxParallel: view.maxParallel, usage: view.usage, errors: view.errors };
    })(),
    claimed: (ws) => {
      try {
        return Object.keys(readState().workspaces[ws]?.repos ?? {}).length > 0;
      } catch {
        return false;
      }
    },
    emit: (path, text) => {
      if (path === undefined) {
        process.stdout.write(text);

        return;
      }

      mkdirSync(dirname(path), { recursive: true, mode: 0o700 });
      const tmp = `${path}.${process.pid}.tmp`;
      writeFileSync(tmp, text, { mode: 0o600 });
      renameSync(tmp, path);
    },
    generator: `overbridge ${overbridgeVersion()}`,
  };
}

/** What `statsExport` wrote. `live` is a full export (no `--ws`, `--hours` or `--out`): the file the server keeps current and `status.json` describes. */
export interface StatsExportResult {
  path?: string;
  lines: number;
  mode: ExportMode;
  live: boolean;
}

/** `overbridge stats export`. Returns the lines written, and the path (undefined for stdout) for the caller to report. */
export function statsExport(args: string[], deps: StatsDeps = defaultStatsDeps(), outDefault = defaultExportPath()): StatsExportResult {
  const { values, positionals } = parseArgs({ args, options: { ws: { type: "string" }, hours: { type: "string" }, out: { type: "string" }, offline: { type: "boolean" }, "full-commands": { type: "boolean" } }, allowPositionals: true, strict: true });

  if (positionals.length) throw new OverbridgeError(STATS_USAGE);
  const hours = values.hours === undefined ? undefined : Number(values.hours);

  if (hours !== undefined && !(hours > 0)) throw new OverbridgeError(STATS_USAGE);
  const now = deps.now();
  const since = hours === undefined ? undefined : now - hours * 3600_000;
  const known = deps.store.workspaces();

  if (values.ws && !known.includes(values.ws)) throw new OverbridgeError(`no history for ${values.ws}`);

  const idleDays = deps.idleDays ?? 7;

  const workspaces = (values.ws ? [values.ws] : known).map((ws) => {
    const links = deps.links(ws, values.offline === true);
    // idle time reads the whole history, not the window: a window with no turns is not an idle workspace
    const all = deps.store.read(ws);
    const last = lastTurnAt(all);
    const base = last ?? (links?.created ? Date.parse(links.created) : Number.NaN);
    const days = Number.isNaN(base) ? undefined : Math.max(0, (now - base) / 86_400_000);

    return { ws, records: all.filter((r) => r.at >= (since ?? 0)), all, links, idle: days === undefined ? undefined : { days, candidate: days >= idleDays && (deps.claimed?.(ws) ?? false) } };
  });

  const lines = buildExport({ workspaces, now, since, generator: deps.generator, fullCommands: values["full-commands"] === true, prices: deps.prices, maxParallel: deps.maxParallel, usage: deps.usage && { series: deps.usage.series(), gapMs: deps.usage.gapMs, workingHours: deps.usage.workingHours }, errors: deps.errors?.() });
  const path = values.out === "-" ? undefined : (values.out ?? outDefault);
  deps.emit(path, lines.map((l) => JSON.stringify(l)).join("\n") + "\n");

  const mode = values.offline === true ? ExportMode.Offline : ExportMode.Online;
  const live = values.ws === undefined && hours === undefined && values.out === undefined;

  return path === undefined ? { lines: lines.length, mode, live } : { path, lines: lines.length, mode, live };
}

export function statsCommand(args: string[], deps?: StatsDeps): number {
  const [sub, ...rest] = args;

  if (sub !== "export") throw new OverbridgeError(STATS_USAGE);
  const startedAt = Date.now();
  const r = statsExport(rest, deps);

  // a full export by hand replaces the live file, so its status must say so too
  if (r.live && r.path) {
    writeExportStatus(statusAfterSuccess(readExportStatus(), { path: r.path, mode: r.mode, startedAt, durationMs: Date.now() - startedAt, lines: r.lines }));
  }

  if (r.path) console.error(`wrote ${r.lines} lines to ${r.path}`);

  return 0;
}
