import { mkdirSync, readdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { isJsonObject, numberField, parseJson, stringField } from "./json";
import { metaDir } from "./paths";

/**
 * `<meta>/export/status.json`: when the stats export at `defaultExportPath` was last written and how, so a reader can tell a
 * fresh export from a stale or failing one without parsing the export itself.
 */

export const ExportMode = { Offline: "offline", Online: "online" } as const;

export type ExportMode = (typeof ExportMode)[keyof typeof ExportMode];

export interface ExportStatus {
  v: 1;
  /** The export file this status describes. */
  path: string;
  /** Epoch ms when the last export that succeeded started; 0 before the first. */
  exportedAt: number;
  mode: ExportMode;
  lines: number;
  durationMs: number;
  /** Epoch ms when the last export that read `gh` (`ExportMode.Online`) started; 0 before the first. */
  onlineAt: number;
  /** Why the last attempt failed, when it did; the fields above still describe the export on disk. */
  error?: string;
  failedAt?: number;
}

/** Where `stats export` writes without `--out`, and the file the server keeps current. */
export const defaultExportPath = () => join(metaDir(), "export", "overbridge-stats.jsonl");

/** The `stats export` arguments for a live export in `mode`. */
export const exportArgs = (mode: ExportMode): string[] => (mode === ExportMode.Offline ? ["--offline"] : []);

export const exportStatusFile = () => join(metaDir(), "export", "status.json");

const isMode = (v: string | undefined): v is ExportMode => v === ExportMode.Offline || v === ExportMode.Online;

/** The status on disk, or undefined when it is missing or unreadable. */
export function readExportStatus(file = exportStatusFile()): ExportStatus | undefined {
  try {
    const raw = parseJson(readFileSync(file, "utf8"));

    if (!isJsonObject(raw) || raw.v !== 1) {
      return undefined;
    }

    const mode = stringField(raw, "mode");
    const path = stringField(raw, "path");

    if (!isMode(mode) || path === undefined) {
      return undefined;
    }

    const status: ExportStatus = {
      v: 1,
      path,
      mode,
      exportedAt: numberField(raw, "exportedAt") ?? 0,
      lines: numberField(raw, "lines") ?? 0,
      durationMs: numberField(raw, "durationMs") ?? 0,
      onlineAt: numberField(raw, "onlineAt") ?? 0,
    };

    const error = stringField(raw, "error");
    const failedAt = numberField(raw, "failedAt");

    if (error !== undefined) {
      status.error = error;
    }

    if (failedAt !== undefined) {
      status.failedAt = failedAt;
    }

    return status;
  } catch {
    return undefined;
  }
}

/** Write by rename, so a reader never sees half a file; 0600 like the export. */
export function writeExportStatus(status: ExportStatus, file = exportStatusFile()): void {
  mkdirSync(dirname(file), { recursive: true, mode: 0o700 });
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(status), { mode: 0o600 });
  renameSync(tmp, file);
}

/** The status after an export of `lines` lines that started at `startedAt` and took `durationMs`. */
export function statusAfterSuccess(previous: ExportStatus | undefined, o: { path: string; mode: ExportMode; startedAt: number; durationMs: number; lines: number }): ExportStatus {
  return {
    v: 1,
    path: o.path,
    mode: o.mode,
    exportedAt: o.startedAt,
    lines: o.lines,
    durationMs: o.durationMs,
    onlineAt: o.mode === ExportMode.Online ? o.startedAt : (previous?.onlineAt ?? 0),
  };
}

/** The status after a failed attempt: what is on disk is unchanged, so the last success stays. */
export function statusAfterFailure(previous: ExportStatus | undefined, o: { path: string; mode: ExportMode; at: number; error: string }): ExportStatus {
  const base: ExportStatus = previous ?? { v: 1, path: o.path, mode: o.mode, exportedAt: 0, lines: 0, durationMs: 0, onlineAt: 0 };

  return { ...base, error: o.error, failedAt: o.at };
}

/** The newest mtime (epoch ms) of the files in `dir`; 0 when it is missing or empty. */
export function newestMtime(dir: string): number {
  try {
    return readdirSync(dir).reduce((newest, f) => {
      try {
        return Math.max(newest, statSync(join(dir, f)).mtimeMs);
      } catch {
        // removed between the listing and the stat
        return newest;
      }
    }, 0);
  } catch {
    return 0;
  }
}
