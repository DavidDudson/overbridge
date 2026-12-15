/** The real readers behind `GET /view/<path>`: the files the panes read too. Never loaded by the hook. */
import { readAgentDetail } from "./agent-state";
import { readTurn } from "./gauge";
import type { ViewReaders } from "./gui-views";
import { localReviewRows } from "./local-review";
import { metaDir } from "./paths";
import { loadPerf } from "./perf-cache";
import { findingsView } from "./perf-findings";
import { readPrList } from "./prlist-data";
import { listRequests } from "./request-store";
import { waitingRows } from "./requests-view";
import { readState } from "./state";
import { readTopCache } from "./top";
import { readTurnRing } from "./turn-snapshot";
import { readWorklist } from "./worklist-data";

export const realViewReaders = (now: () => number = Date.now): ViewReaders => ({
  state: () => readState(),
  agent: (ws) => readAgentDetail(ws),
  turn: (ws) => readTurn(ws),
  top: (ws) => readTopCache(ws),
  worklist: () => readWorklist(),
  prList: (kind) => readPrList(kind),
  stats: () => {
    const perf = loadPerf();

    return { at: perf.at, idleDays: perf.idleDays, idle: perf.idle, findings: findingsView(0, now()).stats };
  },
  ring: (ws) => readTurnRing(metaDir(), ws),
  requests: () => waitingRows(listRequests(metaDir()), now()),
  review: (state) => localReviewRows(state),
});
