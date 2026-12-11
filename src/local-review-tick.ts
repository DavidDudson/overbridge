import { readAgentAt, readAgentDetail, type AgentState } from "./agent-state";
import { icebox } from "./icebox";
import { reportError } from "./engine-error";
import type { Thrown } from "./log";
import { awaitsLocalReview, expiryDue, LOCAL_REVIEW_NEXT } from "./local-review";
import { defaultMux, type Mux } from "./mux";
import { isOrchestrationTab } from "./orchestration";
import { loadRootLayers } from "./project-config";
import { IceboxReason, readState, type State, type WorkspaceState } from "./state";
import { errorMessage, log } from "./util";

export interface LocalReviewDeps {
  state: () => State;
  live: (ws: string, w: WorkspaceState) => boolean;
  agent: (ws: string) => { state: AgentState | undefined; atMs: number | undefined };
  focused: () => string | undefined;
  idleMinutes: () => number;
  freeze: (ws: string) => Promise<void>;
  now: () => number;
  log: (line: string) => void;
  report: (ws: string, e: Thrown) => void;
}

export async function localReviewTick(deps: LocalReviewDeps): Promise<string[]> {
  const state = deps.state();
  const focused = deps.focused();
  const idleMinutes = deps.idleMinutes();
  const now = deps.now();

  const due = Object.entries(state.workspaces)
    .filter(([ws, w]) => !isOrchestrationTab(ws) && w.localReview !== undefined && expiryDue({ w, live: deps.live(ws, w), agent: deps.agent(ws), focused: focused === ws }, now, idleMinutes))
    .map(([ws]) => ws);

  const frozen: string[] = [];

  for (const ws of due) {
    try {
      await deps.freeze(ws);
      frozen.push(ws);
      deps.log(`${ws} waited ${idleMinutes}m for local review: iceboxed, listed in the Local review tab`);
    } catch (e) {
      deps.log(`${ws} could not be iceboxed for local review: ${errorMessage(e)}`);
      deps.report(ws, e);
    }
  }

  return frozen;
}

export const defaultLocalReviewDeps = (mux: Mux = defaultMux()): LocalReviewDeps => ({
  state: readState,
  live: awaitsLocalReview,
  agent: (ws) => ({ state: readAgentDetail(ws)?.state, atMs: readAgentAt(ws) }),
  focused: () => (mux.inSession() ? mux.currentTab() : undefined),
  idleMinutes: () => loadRootLayers().watch.localReviewIdleMinutes,
  freeze: async (ws) => {
    await icebox(ws, { reason: IceboxReason.LocalReview, next: LOCAL_REVIEW_NEXT });
  },
  now: Date.now,
  log,
  report: (ws, e) => reportError("watch", e, { what: "local review icebox", ws }),
});

export const runLocalReviewTick = async (): Promise<string[]> => (loadRootLayers().watch.localReview ? localReviewTick(defaultLocalReviewDeps()) : []);
