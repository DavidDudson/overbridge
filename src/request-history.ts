// A request's decisions and outcomes in the workspace's history, so @perf and `overbridge history` can see how often agents ask.
import { historyStore, type RequestHistoryRecord } from "./history";
import type { RequestRecord, RequestResult } from "./request-store";

export type HistoryWriter = (ws: string, record: RequestHistoryRecord) => void;

/** The default writer: the workspace's own history file. A failed write is dropped: history never stops a request. */
export const writeHistory: HistoryWriter = (ws, record) => {
  try {
    historyStore().append(ws, record);
  } catch {
    // best effort
  }
};

export function requestEvent(rec: Pick<RequestRecord, "argv" | "tainted" | "decision">, event: RequestHistoryRecord["event"], at: number, result?: Pick<RequestResult, "exit" | "ms">): RequestHistoryRecord {
  const out: RequestHistoryRecord = { kind: "request", at, event, program: rec.argv[0] ?? "", tainted: rec.tainted };

  if (rec.decision) out.decision = rec.decision;

  if (result) {
    out.exit = result.exit;
    out.ms = Math.round(result.ms);
  }

  return out;
}
