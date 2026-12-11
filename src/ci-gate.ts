import type { CheckContext } from "./nudge";
import type { PrRow } from "./pr-rows";

export const isRunning = (c: Pick<CheckContext, "status" | "state">): boolean => (c.status !== undefined ? c.status !== "COMPLETED" : c.state === "PENDING" || c.state === "EXPECTED");

export function pendingChecks(contexts: readonly CheckContext[]): string[] {
  const names = contexts.flatMap((c) => (isRunning(c) ? [c.name ?? c.context ?? ""] : []));

  return [...new Set(names)].toSorted();
}

const onlyGates = (row: PrRow, gate: RegExp | undefined): boolean => {
  const pending = row.pending ?? [];

  return gate !== undefined && row.ci === "pending" && row.checksCut !== true && pending.length > 0 && pending.every((name) => gate.test(name));
};

export function gateRow(row: PrRow, gate: RegExp | undefined): PrRow {
  const { gated, ...rest } = row;
  const raw: PrRow = gated ? { ...rest, ci: "pending" } : row;

  return onlyGates(raw, gate) ? { ...raw, ci: "success", gated: true } : raw;
}

export const gateRows = (rows: readonly PrRow[], gateOf: (slug: string) => RegExp | undefined): PrRow[] => rows.map((row) => gateRow(row, gateOf(row.repo)));
