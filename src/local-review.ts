import { isAdmin } from "./admin";
import type { Thrown } from "./log";
import type { AgentState } from "./agent-state";
import { awaitsLocalReview } from "./cleanup-mark";
import { iceboxReason, IceboxReason, isIceboxed, isRemoving, type RiskMark, type State, withState, type WorkspaceState } from "./state";
import { naturalSort } from "./util";
import { idleExpired } from "./watch";

export const LOCAL_REVIEW_NEXT = "the user is reviewing this work locally: wait for their word before you push or open a PR";

export interface ExpiryFacts {
  w: WorkspaceState;
  live: boolean;
  agent: { state: AgentState | undefined; atMs: number | undefined };
  focused: boolean;
}

export function expiryDue(f: ExpiryFacts, nowMs: number, idleMinutes: number): boolean {
  if (!f.live || f.focused || f.w.review !== undefined || isAdmin(f.w) || isRemoving(f.w, nowMs) || isIceboxed(f.w)) {
    return false;
  }

  return idleExpired(f.agent.state, f.agent.atMs, nowMs, idleMinutes);
}

/** Takes a workspace's local-review mark back; an icebox kept for the review becomes a plain one. */
export function clearLocalReview(ws: string): void {
  withState((s) => {
    const w = s.workspaces[ws];

    if (!w) throw new Error(`no workspace ${ws}`);

    delete w.localReview;

    if (w.iceboxed && iceboxReason(w.iceboxed) === IceboxReason.LocalReview) {
      w.iceboxed = { ...w.iceboxed, reason: IceboxReason.Frozen };
    }
  });
}

export interface LocalReviewRow {
  ws: string;
  summary: string;
  since: string;
  claims: string[];
  iceboxed: boolean;
  risks: RiskMark[];
}

const iceboxedForReview = (w: WorkspaceState): boolean => w.iceboxed !== undefined && iceboxReason(w.iceboxed) === IceboxReason.LocalReview;

export function localReviewRows(state: State, report: (ws: string, e: Thrown) => void = () => {}, live: (ws: string, w: WorkspaceState) => boolean = awaitsLocalReview): LocalReviewRow[] {
  return Object.entries(state.workspaces)
    .flatMap(([ws, w]): LocalReviewRow[] => {
      try {
        const iceboxed = iceboxedForReview(w);

        if (!iceboxed && (w.iceboxed || isRemoving(w, Date.now()) || !live(ws, w))) {
          return [];
        }

        const claims = Object.entries(w.repos ?? {}).map(([repo, c]) => `${repo}:${c.branch ?? "?"}`);
        const since = String((iceboxed ? w.iceboxed?.since : w.localReview?.at) ?? "");

        return [{ ws, summary: w.localReview?.summary ?? "", since, claims, iceboxed, risks: w.localReview?.risks ?? [] }];
      } catch (e) {
        report(ws, e);

        return [];
      }
    })
    .toSorted((a, b) => b.since.localeCompare(a.since) || naturalSort(a.ws, b.ws));
}

export { awaitsLocalReview } from "./cleanup-mark";
