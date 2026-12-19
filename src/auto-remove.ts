import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { isAdmin } from "./admin";
import { ensureAgentPane, shouldKeepAgent } from "./agent-keep";
import { sessionEndedForGood } from "./agent-state";
import { openProposals } from "./change-proposal-store";
import { isJsonObject, isJsonString, parseJson } from "./json";
import { type MuxView, readView } from "./mux-view";
import { metaDir } from "./paths";
import { isOrchestrationTab } from "./orchestration";
import { ensureOrchestrationTabs } from "./orchestration-keep";
import { CleanupCause } from "./cleanup-log";
import { beginRemoval, Landing } from "./remove";
import { isIceboxed, readState, type State, workspaceFault } from "./state";
import { gitClean, readTopCacheChecked } from "./top";
import { errorMessage } from "./util";

/** How long one sidebar trusts a git check of an ended workspace, or waits after a throw, before trying again. */
export const GIT_RECHECK_MS = 10_000;

export interface ReapDeps {
  endedForGood: (ws: string) => boolean;
  gitClean: (ws: string) => boolean;
  /** Start removing `ws`; returns why it refused, or undefined once under way. */
  remove: (ws: string) => string | undefined;
  now: () => number;
  openProposals: (ws: string) => number;
}

/** A sidebar entry the reaper looks at. */
export interface ReapCandidate {
  tab: string;
  /** A failed earlier removal; the workspace waits for the user instead of failing again every poll. */
  error?: string;
  /** The entry could not be read (bad cache or state record); the reaper leaves it alone. */
  fault?: string;
  /** An admin workspace: it ends only when the user removes it. */
  admin?: boolean;
}

/** What one reap found: the ended workspaces kept for unsaved work, and those a check or removal threw on. */
export interface ReapResult {
  unsaved: ReadonlySet<string>;
  /** Workspace to the message of what threw; retried after `GIT_RECHECK_MS`. */
  faults: ReadonlyMap<string, string>;
}

/** What the last look at an ended workspace found, trusted for `GIT_RECHECK_MS`. */
type Memo = { atMs: number; clean: boolean } | { atMs: number; fault: string };

const defaultDeps = (): ReapDeps => ({
  endedForGood: (ws) => sessionEndedForGood(ws),
  gitClean,
  remove: (ws) => beginRemoval(ws, { landing: Landing.IfFocused, cause: CleanupCause.SessionEnded }),
  now: Date.now,
  openProposals: (ws) => openProposals(metaDir(), ws),
});

/**
 * Removes every workspace whose session the user closed on purpose and whose git work is all pushed, one workspace at a
 * time: a throw (gone from state since the list was built, a locked state file) is reported for that workspace alone.
 */
export function createReaper(deps: ReapDeps = defaultDeps()): (candidates: readonly ReapCandidate[]) => ReapResult {
  const memos = new Map<string, Memo>();
  const fresh = (m: Memo) => deps.now() - m.atMs < GIT_RECHECK_MS;

  const isClean = (ws: string): boolean => {
    const memo = memos.get(ws);

    if (memo && "clean" in memo && fresh(memo)) {
      return memo.clean;
    }

    const clean = deps.gitClean(ws);
    memos.set(ws, { atMs: deps.now(), clean });

    return clean;
  };

  return (candidates) => {
    const unsaved = new Set<string>();
    const faults = new Map<string, string>();
    const seen = new Set<string>();

    for (const c of candidates) {
      if (isOrchestrationTab(c.tab) || c.admin === true || c.error !== undefined || c.fault !== undefined) continue;
      const memo = memos.get(c.tab);

      if (memo && "fault" in memo && fresh(memo)) {
        seen.add(c.tab);
        faults.set(c.tab, memo.fault);
        continue;
      }

      try {
        if (!deps.endedForGood(c.tab) || deps.openProposals(c.tab) > 0) continue;
        seen.add(c.tab);

        if (!isClean(c.tab)) {
          unsaved.add(c.tab);
          continue;
        }

        deps.remove(c.tab);
      } catch (e) {
        const fault = errorMessage(e);
        seen.add(c.tab);
        memos.set(c.tab, { atMs: deps.now(), fault });
        faults.set(c.tab, fault);
      }
    }

    [...memos.keys()].filter((ws) => !seen.has(ws)).forEach((ws) => memos.delete(ws));

    return { unsaved, faults };
  };
}

/** How long the reaper's marks stay true: a tick that stopped leaves the cards unmarked rather than stale. */
export const REAP_MARKS_MAX_AGE_MS = 60_000;

const reapMarksPath = (meta: string): string => join(meta, "reap.json");

/** Publish what the last keep tick found, for the sidebars to show: the reaper runs in obd's child, a pane only reads this. */
export function writeReapMarks(meta: string, r: ReapResult, nowMs: number): void {
  const path = reapMarksPath(meta);
  const tmp = `${path}.${process.pid}.tmp`;

  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(tmp, JSON.stringify({ at: nowMs, unsaved: [...r.unsaved], faults: Object.fromEntries(r.faults) }));
  renameSync(tmp, path);
}

/** The marks `writeReapMarks` left, or none when there are none, they are unreadable or older than `REAP_MARKS_MAX_AGE_MS`. */
export function readReapMarks(meta: string, nowMs: number = Date.now()): ReapResult {
  const none: ReapResult = { unsaved: new Set(), faults: new Map() };

  try {
    const raw = parseJson(readFileSync(reapMarksPath(meta), "utf8"));

    if (!isJsonObject(raw) || typeof raw.at !== "number" || nowMs - raw.at > REAP_MARKS_MAX_AGE_MS || !Array.isArray(raw.unsaved) || !isJsonObject(raw.faults)) return none;
    const faults = raw.faults;

    return {
      unsaved: new Set(raw.unsaved.filter(isJsonString)),
      faults: new Map(Object.keys(faults).flatMap((ws) => (isJsonString(faults[ws]) ? [[ws, faults[ws]] as const] : []))),
    };
  } catch {
    return none;
  }
}

export interface KeepTickDeps {
  state: () => State;
  view: () => MuxView;
  keepOrchestration: (order: string[]) => unknown;
  keepAgent: (ws: string) => unknown;
  endedForGood: (ws: string) => boolean;
  /** A cache fault of the workspace's top card, which the reaper leaves alone like a bad state record. */
  cacheFault: (ws: string) => string | undefined;
  reap: (candidates: readonly ReapCandidate[]) => ReapResult;
  publish: (r: ReapResult) => void;
}

/**
 * One turn of the layout and cleanup keepers that no pane owns: reopen a missing orchestration tab, bring Claude back in the
 * tab in view, then remove the workspaces that ended for good with their work pushed, and publish what the reaper found.
 * obd runs it every few seconds, so with no sidebar open the keepers still run, and two sidebars never run it twice.
 */
export function keepTick(deps: KeepTickDeps): ReapResult {
  const state = deps.state();
  const view = deps.view();

  const failures: string[] = [];
  const isolated = (what: string, step: () => void) => {
    try {
      step();
    } catch (error) {
      failures.push(`${what}: ${error instanceof Error ? error.message : String(error)}`);
    }
  };

  isolated("orchestration tabs", () => deps.keepOrchestration(view.order));

  if (view.focused !== undefined && shouldKeepAgent(state.workspaces[view.focused], deps.endedForGood(view.focused), true)) {
    isolated("agent pane", () => deps.keepAgent(view.focused as string));
  }

  const candidates = Object.entries(state.workspaces)
    .filter(([, w]) => !w.removing && !isIceboxed(w))
    .map(([tab, w]): ReapCandidate => ({ tab, error: w.removeError, fault: workspaceFault(w) ?? deps.cacheFault(tab), admin: isAdmin(w) }));
  const reaped = deps.reap(candidates);

  deps.publish(reaped);

  if (failures.length > 0) throw new Error(`keep tick: ${failures.join("; ")}`);

  return reaped;
}

/** `overbridge keep tick`: one `keepTick` over the real state, multiplexer and git. */
export function keepTickNow(): ReapResult {
  const meta = metaDir();

  return keepTick({
    state: readState,
    view: readView,
    keepOrchestration: ensureOrchestrationTabs,
    keepAgent: (ws) => ensureAgentPane(ws),
    endedForGood: (ws) => sessionEndedForGood(ws),
    cacheFault: (ws) => readTopCacheChecked(ws).fault,
    reap: createReaper(),
    publish: (r) => writeReapMarks(meta, r, Date.now()),
  });
}
