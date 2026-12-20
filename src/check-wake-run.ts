import { isAdmin } from "./admin";
import { readAgentAt, readAgentDetail, type AgentState } from "./agent-state";
import { liveHolder } from "./check-hold-run";
import { pendingCount, pendingEntries, readyBatches, sweepLost, type WakeBatch, type WakeCheck, type WakeFile, wakeEvent, wakeEventId, wakePrompt, WakeStep, wakeStep, withoutDelivered } from "./check-wake";
import { type InboxEvent, type InboxFile, markRead, patchEvent } from "./inbox";
import { readInbox, updateInbox } from "./inbox-store";
import { reportError } from "./engine-error";
import { dropWake, readWake, updateWake, wakeWorkspaces, writeWakeReport } from "./check-wake-store";
import { icebox, thaw } from "./icebox";
import { defaultMux, type Mux } from "./mux";
import { isOrchestrationTab } from "./orchestration";
import { findPane } from "./panes";
import { type CheckWakeConfig } from "./project-config";
import { loadRootLayers } from "./config-read";
import { IceboxReason, iceboxReason, isRemoving, readState, type State, type WorkspaceState } from "./state";
import { requireTab, TabFocus } from "./tab";
import { errorMessage, log } from "./util";
import { isResting } from "./watch";
import { deliverTo } from "./watch-run";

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
  deliver: (ws: string, prompt: string) => Promise<string>;
  thaw: (ws: string, prompt: string) => void;
  icebox: (ws: string, next: string) => Promise<void>;
  now: () => number;
  log: (line: string) => void;
  /** The workspace's inbox: every finished batch is an event there before it is typed, and the backoff of refused deliveries lives in it, so it holds across the one process a tick is. */
  inbox: { read: (ws: string) => InboxFile; update: (ws: string, fn: (file: InboxFile) => InboxFile) => boolean };
}

export interface WakeReport {
  delivered: string[];
  thawed: string[];
  iceboxed: string[];
}

const REFUSED_RETRY_MS = 30_000;
const REFUSED_RETRY_MAX_MS = 15 * 60_000;

/** Typing stops after this many refusals or this long since the batch finished: the event then waits in the inbox, and the wake entry is done. */
export const GIVE_UP_ATTEMPTS = 8;
export const GIVE_UP_AFTER_MS = 60 * 60_000;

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

interface Attempt {
  deps: WakeDeps;
  ws: string;
  ready: WakeBatch[];
  id: string;
  now: number;
}

/** Writes the results out, makes the event and types it; throws when any of that fails, the event kept either way. */
async function typeResults(a: Attempt): Promise<void> {
  const { deps, ws, ready, id, now } = a;
  let reportPath: string | undefined;
  let reportFailure: unknown;

  try {
    reportPath = deps.report(ws, ready);
  } catch (e) {
    reportFailure = e;
  }

  // not typed unless the event is stored: a delivery with no durable record can neither back off nor be read later
  if (!deps.inbox.update(ws, (f) => (f.events.some((ev) => ev.id === id) ? f : { events: [...f.events, wakeEvent(ready, reportPath, now)] }))) {
    throw new Error("the inbox is locked");
  }

  if (reportFailure !== undefined || reportPath === undefined) {
    throw reportFailure ?? new Error("the check results could not be written");
  }

  deps.log(await deps.deliver(ws, wakePrompt(ready, reportPath)));
}

/** A refused delivery: back off on disk, or give up typing once it has failed `GIVE_UP_ATTEMPTS` times or for `GIVE_UP_AFTER_MS`. Returns the refusal count. */
function noteRefusal(a: Attempt, known: InboxEvent | undefined, cause: unknown): number {
  const { deps, ws, ready, id, now } = a;
  const attempts = (known?.attempts ?? 0) + 1;
  const gaveUp = attempts >= GIVE_UP_ATTEMPTS || now - (known?.atMs ?? now) >= GIVE_UP_AFTER_MS;
  const retryAtMs = now + Math.min(REFUSED_RETRY_MAX_MS, REFUSED_RETRY_MS * 2 ** (attempts - 1));

  const stored = deps.inbox.update(ws, (f) => patchEvent(f, id, gaveUp ? { attempts, gaveUpAtMs: now } : { attempts, retryAtMs }));

  if (gaveUp && stored) {
    deps.update(ws, (f) => withoutDelivered(f, ready));
    deps.log(`check wake for ${ws}: gave up typing the results after ${attempts} refusals (${errorMessage(cause)}); they wait in its inbox`);
  }

  return attempts;
}

/** Records the ready batches in the inbox, then types them into the agent's session. A refusal is retried with growing gaps kept on disk; past `GIVE_UP_*` typing stops, the wake entry ends and the event stays unread in the inbox. */
async function deliverReady(deps: WakeDeps, ws: string, ready: WakeBatch[], now: number, report: WakeReport): Promise<void> {
  const id = wakeEventId(ready);
  const known = deps.inbox.read(ws).events.find((ev) => ev.id === id);
  const attempt: Attempt = { deps, ws, ready, id, now };

  // given up, or read by the agent through `inbox read` meanwhile: typing it now would hand over the same results twice
  if (known?.gaveUpAtMs !== undefined || known?.readAtMs !== undefined) {
    deps.update(ws, (f) => withoutDelivered(f, ready));

    return;
  }

  if (known?.retryAtMs !== undefined && now < known.retryAtMs) {
    return;
  }

  try {
    await typeResults(attempt);
  } catch (e) {
    // one error per streak: the same refusal every tick buried the error log
    if (noteRefusal(attempt, known, e) === 1) {
      throw e;
    }

    return;
  }

  deps.inbox.update(ws, (f) => markRead(f, [id], now));
  deps.update(ws, (f) => withoutDelivered(f, ready));

  report.delivered.push(ws);
}

async function wakeOne(deps: WakeDeps, ws: string, report: WakeReport): Promise<void> {
  const w = deps.state().workspaces[ws];

  if (!w || isRemoving(w)) {
    deps.log(`check wake for ${ws}: dropped ${pendingCount(deps.read(ws))} queued checks and their results: it is no longer a workspace`);
    deps.drop(ws);

    return;
  }

  const now = deps.now();
  deps.update(ws, (f) => sweepLost(f, (c) => deps.live(ws, c), now));
  const file = deps.read(ws);
  const ready = readyBatches(file);
  const step = stepFor(deps, ws, w, file, now);

  if (step !== WakeStep.Deliver && ready.length) {
    // the agent is busy or away: a refusal streak ends, so the next delivery is tried at once
    deps.inbox.update(ws, (f) => patchEvent(f, wakeEventId(ready), { retryAtMs: undefined }));
  }

  switch (step) {
    case WakeStep.Deliver:
      await deliverReady(deps, ws, ready, now, report);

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

/** Whether `ws` has a tab with its agent pane open; true outside a session, where panes cannot be read. */
export function hasAgentPane(ws: string, mux: Mux): boolean {
  return !mux.inSession() || (mux.tabs().includes(ws) && findPane(mux.listPanes(), ws, "claude") !== undefined);
}

const defaultWakeDeps = (mux: Mux = defaultMux()): WakeDeps => ({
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
  inbox: { read: (ws) => readInbox(ws), update: (ws, fn) => updateInbox(ws, fn) },
});

export const runWakeTick = (): Promise<WakeReport> => wakeTick(defaultWakeDeps());
