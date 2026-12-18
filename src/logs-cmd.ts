import { readFileSync } from "node:fs";
import { basename } from "node:path";
import { isLogLevel, type LogFile, type LogLevel, LOG_LEVELS } from "./log";
import { logsDir, realLogFs } from "./log-run";

// `overbridge logs ls|tail|path [component]`: read-only views of `<meta>/logs`. Pure over the file list and a reader; `logsCommand` is the I/O.

export const LOGS_USAGE = "usage: overbridge logs ls | tail [component] [--lines n] [--level error|warn|info|debug] | path [component]";

export const DEFAULT_TAIL_LINES = 50;

/** The files of `component` (every component when unset), newest write first. */
export function filesOf(files: readonly LogFile[], component?: string): LogFile[] {
  return files.filter((f) => !component || f.component === component).sort((a, b) => b.mtimeMs - a.mtimeMs || b.path.localeCompare(a.path));
}

/** One line per component: files, size and last write. */
export function lsLines(files: readonly LogFile[], now: number): string[] {
  const by = new Map<string, LogFile[]>();

  for (const f of files) by.set(f.component, [...(by.get(f.component) ?? []), f]);

  if (!by.size) return ["no logs yet"];

  return [...by.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([component, list]) => {
      const bytes = list.reduce((n, f) => n + f.bytes, 0);
      const last = Math.max(...list.map((f) => f.mtimeMs));

      return `${component.padEnd(12)} ${String(list.length).padStart(3)} files ${(bytes / 1024).toFixed(0).padStart(7)} KB  last write ${Math.max(0, Math.round((now - last) / 1000))}s ago`;
    });
}

/** The last `n` log lines at or above `level`, oldest first. Files are read newest first until enough lines are found. */
export function tailLines(files: readonly LogFile[], read: (path: string) => string, n: number, level: LogLevel = "debug"): string[] {
  const rank = (l: string) => LOG_LEVELS.findIndex((x) => x === l);

  const keep = (line: string): boolean => {
    // every line is written by `formatLine`, so its level is the first `"level"` field; a line that has none is kept
    const lv = /"level":"(\w+)"/.exec(line)?.[1] ?? "";

    return lv === "" || rank(lv) <= rank(level);
  };

  const out: string[] = [];

  for (const f of files) {
    const lines = read(f.path).split("\n").filter((l) => l && keep(l));

    out.unshift(...lines);

    if (out.length >= n) break;
  }

  return out.slice(-n);
}

interface LogsArgs {
  positional: string[];
  lines: number;
  level: LogLevel;
}

function parseLogsArgs(rest: readonly string[]): LogsArgs {
  const positional: string[] = [];
  let lines = DEFAULT_TAIL_LINES;
  let level: LogLevel = "debug";

  for (let i = 0; i < rest.length; i++) {
    const a = rest[i] ?? "";

    if (a === "--lines" || a === "-n") lines = Number(rest[++i]);
    else if (a === "--level") {
      const v = rest[++i];

      if (!isLogLevel(v)) throw new Error(LOGS_USAGE);
      level = v;
    } else if (a.startsWith("-")) throw new Error(LOGS_USAGE);
    else positional.push(a);
  }

  if (!(lines > 0) || positional.length > 1) throw new Error(LOGS_USAGE);

  return { positional, lines, level };
}

export function logsCommand(args: readonly string[], now = Date.now()): string[] {
  const [sub, ...rest] = args;
  const { positional, lines, level } = parseLogsArgs(rest);
  const component = positional[0];
  const files = realLogFs.list(logsDir());

  if (sub === "ls" && component === undefined) return lsLines(files, now);

  if (sub === "path") {
    const newest = filesOf(files, component)[0];

    return [newest ? newest.path : logsDir()];
  }

  if (sub === "tail") {
    const mine = filesOf(files, component);

    if (!mine.length) return [component ? `no logs for ${component}` : "no logs yet"];

    return tailLines(mine, (p) => readFileSync(p, "utf8"), Math.floor(lines), level);
  }

  throw new Error(LOGS_USAGE);
}

export const logFileLabel = (f: LogFile): string => basename(f.path);
