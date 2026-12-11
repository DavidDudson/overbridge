import { isAdmin } from "./admin";
import type { Thrown } from "./log";
import { stripControl } from "./term";
import type { AgentState } from "./agent-state";
import { iceboxReason, IceboxReason, isIceboxed, isRemoving, type State, type WorkspaceState } from "./state";
import { naturalSort } from "./util";
import { idleExpired } from "./watch";

export const SUMMARY_MAX_CHARS = 200;

export const LOCAL_REVIEW_NEXT = "the user is reviewing this work locally: wait for their word before you push or open a PR";

export function summaryProblem(summary: string | undefined): string | undefined {
  const text = summary?.trim() ?? "";

  if (!text) {
    return 'local-review ready needs --summary "<what the work does, in one line>"';
  }

  if (stripControl(text.replaceAll("\n", "")) !== text.replaceAll("\n", "")) {
    return "--summary must be plain text: it has control characters";
  }

  if (text.includes("\n")) {
    return `--summary must be one line; it has ${text.split("\n").length} lines`;
  }

  if (text.length > SUMMARY_MAX_CHARS) {
    return `--summary is ${text.length} characters; keep it to ${SUMMARY_MAX_CHARS}`;
  }

  return undefined;
}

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

export interface LocalReviewRow {
  ws: string;
  summary: string;
  since: string;
  claims: string[];
}

export function localReviewRows(state: State, report: (ws: string, e: Thrown) => void = () => {}): LocalReviewRow[] {
  return Object.entries(state.workspaces)
    .flatMap(([ws, w]): LocalReviewRow[] => {
      try {
        if (!w.iceboxed || iceboxReason(w.iceboxed) !== IceboxReason.LocalReview) {
          return [];
        }

        const claims = Object.entries(w.repos ?? {}).map(([repo, c]) => `${repo}:${c.branch ?? "?"}`);

        return [{ ws, summary: w.localReview?.summary ?? "", since: String(w.iceboxed.since ?? ""), claims }];
      } catch (e) {
        report(ws, e);

        return [];
      }
    })
    .toSorted((a, b) => b.since.localeCompare(a.since) || naturalSort(a.ws, b.ws));
}

export { awaitsLocalReview, hasPr } from "./cleanup-mark";
