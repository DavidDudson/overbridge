import type { PrRow } from "./pr-rows";

/** Whether a draft's conflicts, red CI and behind-base wait for someone to ask or push. */
export const DraftHold = { Open: "open", Held: "held" } as const;

export type DraftHold = (typeof DraftHold)[keyof typeof DraftHold];

const HOUR_MS = 3_600_000;

/** `Held` for a draft last pushed at least `holdHours` ago, since fixing it would only start CI on work nobody is moving. */
export function draftHoldOf(row: Pick<PrRow, "draft" | "headPushedAt">, nowMs: number, holdHours: number): DraftHold {
  const pushedMs = row.headPushedAt === undefined ? Number.NaN : Date.parse(row.headPushedAt);

  if (!row.draft || holdHours <= 0 || !Number.isFinite(pushedMs)) {
    return DraftHold.Open;
  }

  return nowMs - pushedMs >= holdHours * HOUR_MS ? DraftHold.Held : DraftHold.Open;
}

/** Whether every failing check is also red on the default branch, so no push to the PR fixes them; never for a cut-short check list. */
export function failsOnlyWithMain(row: Pick<PrRow, "failing" | "checksCut">, mainFailing: readonly string[]): boolean {
  if (row.checksCut) {
    return false;
  }

  const failing = row.failing ?? [];
  const red = new Set(mainFailing);

  return failing.length > 0 && failing.every((f) => red.has(f));
}

/** The entry of `red` for `slug`, matched without case. */
export const mainBreakOf = <T>(red: ReadonlyMap<string, T>, slug: string): T | undefined => [...red].find(([s]) => s.toLowerCase() === slug.toLowerCase())?.[1];
