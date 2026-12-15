import { appendFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { HistoryStore } from "./history";
import { isJsonObject, type JsonValue, parseJson } from "./json";
import type { ViewDeps } from "./history-report";
import { metaDir } from "./paths";
import type { PerfViews } from "./perf-cache";
import type { RustMode } from "./project-config";
import type { State } from "./state";
import type { WorkspaceLinks } from "./stats-links";
import type { WorkingHours } from "./working-hours";

// `rust.server` for the perf views: `off` is TypeScript only (the rollback), `shadow` also runs `ob-history perf` and logs the comparison
// to `<meta>/perf-shadow.jsonl` (timings and the first differing path, never a value), `on` lets Rust write the file.

/** One line of the shadow log: timings and flags, never a value. */
export interface ShadowLine {
  at: number;
  ok: boolean;
  equal?: boolean;
  tsMs?: number;
  rustMs?: number;
  diff?: string;
  fallback?: boolean;
  unreadable?: boolean;
}

/** What the Rust side reads besides the history files: the deps file (`crates/ob-history/src/deps.rs`). */
export interface PerfDepsFile {
  prices: ViewDeps["prices"];
  links: Record<string, WorkspaceLinks>;
  maxParallel?: number;
  utcOffsetMinutes: number;
  usageGapMs: number;
  workingHours?: WorkingHours;
  idleDays: number;
  claims: PerfClaim[];
}

interface PerfClaim {
  ws: string;
  created?: string;
  paused: boolean;
}

/** The deps file for the workspaces of `store`: links read once per workspace, and the claims the idle list is made of. */
export function perfDepsFile(store: HistoryStore, deps: ViewDeps, state: State | undefined, idleDays: number, now: number): PerfDepsFile {
  const links: Record<string, WorkspaceLinks> = {};

  for (const ws of store.workspaces()) {
    const l = deps.links?.(ws);

    if (l) links[ws] = l;
  }

  const claims: PerfClaim[] = [];

  for (const [ws, w] of Object.entries(state?.workspaces ?? {})) {
    if (Object.keys(w.repos ?? {}).length === 0) continue;
    const claim: PerfClaim = { ws, paused: Boolean(w.iceboxed || w.removing) };

    if (w.created !== undefined) claim.created = w.created;
    claims.push(claim);
  }

  const file: PerfDepsFile = { prices: deps.prices, links, utcOffsetMinutes: -new Date(now).getTimezoneOffset(), usageGapMs: deps.usage?.gapMs ?? 0, idleDays, claims };

  if (deps.maxParallel !== undefined) file.maxParallel = deps.maxParallel;

  if (deps.usage?.workingHours !== undefined) file.workingHours = deps.usage.workingHours;

  return file;
}

/** The mode to run: "off" when OVERBRIDGE_NO_RUST is set (the kill switch), else `mode`. */
export const perfRustMode = (mode: RustMode, env: Record<string, string | undefined>): RustMode => (env.OVERBRIDGE_NO_RUST && env.OVERBRIDGE_NO_RUST !== "0" ? "off" : mode);

/** The path of the first difference between two parsed values, or undefined when equal. Never holds a value. */
export function firstDiff(a: JsonValue | undefined, b: JsonValue | undefined, path = "$"): string | undefined {
  if (Array.isArray(a) && Array.isArray(b)) {
    for (let i = 0; i < Math.max(a.length, b.length); i++) {
      const d = i >= a.length || i >= b.length ? `${path}[${i}]` : firstDiff(a[i], b[i], `${path}[${i}]`);

      if (d) return d;
    }

    return undefined;
  }

  if (isJsonObject(a) && isJsonObject(b)) {
    const ka = Object.keys(a);
    const kb = Object.keys(b);

    for (const k of new Set([...ka, ...kb])) {
      const d = ka.includes(k) && kb.includes(k) ? firstDiff(a[k], b[k], `${path}.${k}`) : `${path}.${k}`;

      if (d) return d;
    }

    return ka.join() === kb.join() ? undefined : `${path} (key order)`;
  }

  return JSON.stringify(a) === JSON.stringify(b) ? undefined : path;
}

/** What one refresh needs; each is injected so the choice between the two paths is tested with no server, no files and no binary. */
export interface PerfRefresh {
  mode: RustMode;
  now: number;
  /** TypeScript's views, written to the cache file. */
  ts: () => PerfViews;
  /** Asks `ob-history perf` to write `file`; false when it could not (missing binary, exit not 0). */
  rust: (file: string) => boolean;
  /** The cache file, and the scratch file a shadow run writes. */
  file: string;
  shadowFile: string;
  readText: (file: string) => string;
  /** Deletes the scratch file once compared. */
  remove?: (file: string) => void;
  /** Writes TypeScript's views to the cache file (by rename). */
  write: (views: PerfViews, file: string) => void;
  /** Appends one line to the shadow log. */
  log: (line: ShadowLine) => void;
  clock?: () => number;
}

/** One refresh of `perf.json` by the mode; returns when the views were computed. */
export function refreshWithRust(o: PerfRefresh): number {
  const clock = o.clock ?? performance.now.bind(performance);

  if (o.mode === "on") {
    if (o.rust(o.file)) return o.now;
    o.log({ at: o.now, ok: false, fallback: true });
  }

  const t0 = clock();
  const views = o.ts();
  const tsMs = clock() - t0;
  o.write(views, o.file);

  if (o.mode !== "shadow") return views.at;

  const t1 = clock();
  const ok = o.rust(o.shadowFile);
  const rustMs = clock() - t1;

  if (!ok) {
    o.log({ at: o.now, ok: false, tsMs, rustMs });

    return views.at;
  }

  try {
    const mine = JSON.stringify(views);
    const theirs = o.readText(o.shadowFile);
    const equal = mine === theirs;
    const diff = equal ? undefined : (firstDiff(parseJson(mine), parseJson(theirs)) ?? "$ (bytes)");
    const line: ShadowLine = { at: o.now, ok: true, equal, tsMs, rustMs };

    if (diff !== undefined) line.diff = diff;
    o.log(line);
  } catch {
    o.log({ at: o.now, ok: false, tsMs, rustMs, unreadable: true });
  } finally {
    o.remove?.(o.shadowFile);
  }

  return views.at;
}

/** The shadow log, in the meta folder. */
export const perfShadowLog = () => join(metaDir(), "perf-shadow.jsonl");

/** Appends a line to `file`, mode 0600; a log that cannot be written costs nothing. */
export function appendLog(file: string, line: ShadowLine): void {
  try {
    mkdirSync(dirname(file), { recursive: true });
    appendFileSync(file, `${JSON.stringify(line)}\n`, { mode: 0o600 });
  } catch {
    // the comparison is optional
  }
}

/** Runs `ob-history perf` over the deps file; true when it exited 0. */
export function spawnObHistory(args: { meta: string; depsFile: PerfDepsFile; now: number; out: string; env?: Record<string, string | undefined>; timeoutMs?: number }): boolean {
  const deps = `${args.out}.deps.${process.pid}.json`;

  try {
    mkdirSync(dirname(args.out), { recursive: true });
    writeFileSync(deps, JSON.stringify(args.depsFile), { mode: 0o600 });
    const bin = (args.env ?? process.env).OVERBRIDGE_OB_HISTORY || "ob-history";
    const r = Bun.spawnSync({ cmd: [bin, "perf", "--meta", args.meta, "--deps", deps, "--now-ms", String(args.now), "--out", args.out], stdout: "ignore", stderr: "ignore", timeout: args.timeoutMs ?? 10_000 });

    return r.exitCode === 0;
  } catch {
    return false;
  } finally {
    rmSync(deps, { force: true });
  }
}

export const readText = (file: string) => readFileSync(file, "utf8");
