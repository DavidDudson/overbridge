import { isAdmin } from "./admin";
import { readAgentAt, readAgentDetail, type AgentState } from "./agent-state";
import { liveHolder } from "./check-hold-run";
import { pendingCount, pendingEntries, readyBatches, sweepLost, type WakeBatch, type WakeCheck, type WakeFile, wakePrompt, WakeStep, wakeStep, withoutDelivered } from "./check-wake";
import { reportError } from "./engine-error";
import { dropWake, readWake, updateWake, wakeWorkspaces, writeWakeReport } from "./check-wake-store";
import { icebox, thaw } from "./icebox";
import { defaultMux, type Mux } from "./mux";
import { isOrchestrationTab } from "./orchestration";
import { hasAgentPane } from "./panes";
import { type CheckWakeConfig, loadRootLayers } from "./project-config";
import { IceboxReason, iceboxReason, isRemoving, readState, type State, type WorkspaceState } from "./state";
import { requireTab, TabFocus } from "./tab";
import { errorMessage, log } from "./util";
import { isResting } from "./watch";
import { deliverTo } from "./watch-run";

interface RefusedDelivery {
  count: number;
  retryAtMs: number;
}

export interface WakeDeps {
  config: () => CheckWakeConfig;
  workspaces: () => string[];
  read: (ws: string) => WakeFile;
  update: (ws: string, fn: (file: WakeFile) => WakeFile) => boolean;
  drop: (ws: string) => void;
  state: () => State;
  live: (ws: string, check: WakeCheck) => boolean;
  agent: (ws: string) => { state: AgentState | undefined; atMs: number | undefined };
  paneOpen: (ws: string) => boolean;
  focused: () => string | undefined;
  inSession: () => boolean;
  report: (ws: string, batches: readonly WakeBatch[]) => string;
  deliver: (ws: string, prompt: string) => string;
  thaw: (ws: string, prompt: string) => void;
  icebox: (ws: string, next: string) => Promise<void>;
  now: () => number;
  log: (line: string) => void;
  /** workspaces whose last delivery was refused, so a dead pane is retried with growing gaps instead of every tick */
  refused: Map<string, RefusedDelivery>;
}

export interface WakeReport {
  delivered: string[];
  thawed: string[];
  iceboxed: string[];
}

const REFUSED_RETRY_MS = 30_000;
const REFUSED_RETRY_MAX_MS = 15 * 60_000;
const refusedDeliveries = new Map<string, RefusedDelivery>();

const pendingCommands = (file: WakeFile): string[] => pendingEntries(file).map((e) => `${e.repo}: ${e.command}`);

/** What a workspace's queued checks call for now: deliver, thaw, icebox or wait. */
function stepFor(deps: WakeDeps, ws: string, w: WorkspaceState, file: WakeFile, now: number): WakeStep {
  const forChecks = w.iceboxed !== undefined && iceboxReason(w.iceboxed) === IceboxReason.CheckWait;
  const agent = deps.agent(ws);
  const resting = isResting(agent.state);
  const paneOpen = !w.iceboxed && deps.paneOpen(ws);

  return wakeStep({
    ready: readyBatches(file).length > 0,
    pending: pendingCount(file) > 0,
    iceboxedForChecks: forChecks,
    iceboxedOtherwise: w.iceboxed !== undefined && !forChecks,
    ordinary: !w.review && !isAdmin(w) && !isOrchestrationTab(ws),
    focused: deps.focused() === ws,
    agentBusy: paneOpen && agent.state !== undefined && !resting,
    restingMs: resting && agent.atMs !== undefined ? now - agent.atMs : undefined,
    iceboxAfterMinutes: deps.config().iceboxAfterMinutes,
  });
}

/** Types the ready batches into the agent's pane; a refused delivery is retried with growing gaps. */
function deliverReady(deps: WakeDeps, ws: string, ready: WakeBatch[], now: number, report: WakeReport): void {
  const held = deps.refused.get(ws);

  if (held && now < held.retryAtMs) {
    return;
  }

  try {
    deps.log(deps.deliver(ws, wakePrompt(ready, deps.report(ws, ready))));
  } catch (e) {
    const count = (held?.count ?? 0) + 1;
    deps.refused.set(ws, { count, retryAtMs: now + Math.min(REFUSED_RETRY_MAX_MS, REFUSED_RETRY_MS * 2 ** (count - 1)) });

    // one error per streak: the same refusal every tick buried the error log
    if (count === 1) {
      throw e;
    }

    return;
  }

  deps.refused.delete(ws);

  deps.update(ws, (f) => withoutDelivered(f, ready));

  report.delivered.push(ws);
}

async function wakeOne(deps: WakeDeps, ws: string, report: WakeReport): Promise<void> {
  const w = deps.state().workspaces[ws];

  if (!w || isRemoving(w)) {
    deps.drop(ws);
    deps.refused.delete(ws);

    return;
  }

  const now = deps.now();
  deps.update(ws, (f) => sweepLost(f, (c) => deps.live(ws, c), now));
  const file = deps.read(ws);
  const ready = readyBatches(file);
  const step = stepFor(deps, ws, w, file, now);

  if (step !== WakeStep.Deliver) {
    deps.refused.delete(ws);
  }

  switch (step) {
    case WakeStep.Deliver:
      deliverReady(deps, ws, ready, now, report);

      return;

    case WakeStep.Thaw: {
      // outside the multiplexer a thaw clears `iceboxed` but opens no tab, so the results would reach no one
      if (!deps.inSession()) {
        return;
      }

      deps.thaw(ws, wakePrompt(ready, deps.report(ws, ready)));

      deps.update(ws, (f) => withoutDelivered(f, ready));

      report.thawed.push(ws);

      return;
    }

    case WakeStep.Icebox: {
      await deps.icebox(ws, `its queued checks are still waiting (${pendingCommands(file).join("; ")}); overbridge thaws it with their results when they end`);

      report.iceboxed.push(ws);

      return;
    }

    case WakeStep.Wait:
      return;
  }
}

export async function wakeTick(deps: WakeDeps): Promise<WakeReport> {
  const report: WakeReport = { delivered: [], thawed: [], iceboxed: [] };

  if (!deps.config().enabled) {
    return report;
  }

  for (const ws of deps.workspaces()) {
    try {
      await wakeOne(deps, ws, report);
    } catch (e) {
      deps.log(`check wake for ${ws}: ${errorMessage(e)}`);
      reportError("check-wake", e, { ws, what: "deliver queued check results" });
    }
  }

  return report;
}

export const defaultWakeDeps = (mux: Mux = defaultMux()): WakeDeps => ({
  config: () => loadRootLayers().checkWake,
  workspaces: () => wakeWorkspaces(),
  read: (ws) => readWake(ws),
  update: (ws, fn) => updateWake(ws, fn),
  drop: (ws) => dropWake(ws),
  state: readState,
  live: (ws, c) => liveHolder({ ws, repo: c.repo, command: c.command }, c) !== undefined,
  agent: (ws) => ({ state: readAgentDetail(ws)?.state, atMs: readAgentAt(ws) }),
  paneOpen: (ws) => hasAgentPane(ws, mux),
  focused: () => (mux.inSession() ? mux.currentTab() : undefined),
  inSession: () => mux.inSession(),
  report: writeWakeReport,
  deliver: (ws, prompt) => deliverTo(ws, prompt, mux),
  thaw: (ws, prompt) => thaw(ws, { prompt }, { open: (name, first) => requireTab(name, first, TabFocus.Background, mux, true) }),
  icebox: async (ws, next) => {
    await icebox(ws, { reason: IceboxReason.CheckWait, next });
  },
  now: Date.now,
  log,
  refused: refusedDeliveries,
});

export const runWakeTick = (): Promise<WakeReport> => wakeTick(defaultWakeDeps());
