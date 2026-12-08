import type { PrRow } from "./pr-rows";
import { type Held, keptFindings, readHeld } from "./review-held";
import { ReviewStatus, type State, tryReadState } from "./state";

/** What the reviews table of @prs shows about a request that has a review environment. */
export interface ReviewInfo {
  status: ReviewStatus;
  kept: number;
  total: number;
}

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** The review environment of `row`'s PR, if one is open. */
export const reviewWsFor = (state: Pick<State, "workspaces">, row: Pick<PrRow, "repo" | "number">): string | undefined =>
  Object.entries(state.workspaces).find(([, w]) => w.review && same(w.review.slug, row.repo) && w.review.pr === row.number)?.[0];

/** `rows` with each request's environment status and held counts attached. */
export function decorateRows(rows: readonly PrRow[], state: Pick<State, "workspaces">, held: (ws: string) => Held | undefined = readHeld): PrRow[] {
  return rows.map((row) => {
    const ws = reviewWsFor(state, row);
    const review = ws ? state.workspaces[ws]?.review : undefined;

    if (!ws || !review) return row;

    const h = held(ws);

    return { ...row, review: { status: review.status, kept: h ? keptFindings(h).length : 0, total: h ? h.findings.length : 0 } };
  });
}

const TTL_MS = 2_000;
let memo: { at: number; rows: readonly PrRow[]; out: PrRow[] } | undefined;

/** `decorateRows` over the real state and held files, reread at most every two seconds so a redraw loop stays cheap. */
export function decorated(rows: readonly PrRow[], now = Date.now()): PrRow[] {
  if (memo && memo.rows === rows && now - memo.at < TTL_MS) return memo.out;

  const { state, fault } = tryReadState();

  // a state file that cannot be read leaves the rows undecorated rather than taking the pane down
  if (fault) return [...rows];

  const out = decorateRows(rows, state);
  memo = { at: now, rows, out };

  return out;
}

/** Drop the memo after something changed the held file or the status, so the next draw shows it. */
export const forgetDecorations = () => {
  memo = undefined;
};
