import type { HistoryStore } from "./history";
import type { ViewDeps } from "./history-report";
import type { PerfViews } from "./perf-cache";
import type { State } from "./state";
import type { WorkspaceLinks } from "./stats-links";
import type { WorkingHours } from "./working-hours";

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

/** One claim per workspace that holds a repo. */
function claimsOf(state: State | undefined): PerfClaim[] {
  const claims: PerfClaim[] = [];

  for (const [ws, w] of Object.entries(state?.workspaces ?? {})) {
    if (Object.keys(w.repos ?? {}).length === 0) continue;
    const claim: PerfClaim = { ws, paused: Boolean(w.iceboxed || w.removing) };

    if (w.created !== undefined) claim.created = w.created;
    claims.push(claim);
  }

  return claims;
}

/** The deps file for the workspaces of `store`: links read once per workspace, and the claims the idle list is made of. */
export function perfDepsFile(store: HistoryStore, deps: ViewDeps, state: State | undefined, idleDays: number, now: number): PerfDepsFile {
  const links: Record<string, WorkspaceLinks> = {};

  for (const ws of store.workspaces()) {
    const l = deps.links?.(ws);

    if (l) links[ws] = l;
  }

  const claims = claimsOf(state);
  const file: PerfDepsFile = { prices: deps.prices, links, utcOffsetMinutes: -new Date(now).getTimezoneOffset(), usageGapMs: deps.usage?.gapMs ?? 0, idleDays, claims };

  if (deps.maxParallel !== undefined) file.maxParallel = deps.maxParallel;

  if (deps.usage?.workingHours !== undefined) file.workingHours = deps.usage.workingHours;

  return file;
}

/** What one refresh needs; each is injected so the choice between the two paths is tested with no server, no files and no binary. */
export interface PerfRefresh {
  now: number;
  /** TypeScript's views, written to the cache file when Rust cannot write it. */
  ts: () => PerfViews;
  /** Asks `ob-history perf` to write `file`; false when it could not (missing binary, exit not 0). */
  rust: (file: string) => boolean;
  file: string;
  /** Writes TypeScript's views to the cache file (by rename). */
  write: (views: PerfViews, file: string) => void;
}

/** One refresh of `perf.json`: Rust writes the file, and TypeScript computes it when Rust cannot; returns when the views were computed. */
export function refreshWithRust(o: PerfRefresh): number {
  if (o.rust(o.file)) return o.now;

  const views = o.ts();
  o.write(views, o.file);

  return views.at;
}
