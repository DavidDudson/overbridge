import { failingChecks, type CheckContext } from "./nudge";
import { ciFromRollup, type CiState } from "./pr-look";
import type { PrRow } from "./pr-rows";

export const isRunning = (c: Pick<CheckContext, "status" | "state">): boolean => (c.status !== undefined ? c.status !== "COMPLETED" : c.state === "PENDING" || c.state === "EXPECTED");

/** Whether a check or status is CodeRabbit's: advisory, so it never counts toward CI. */
export const isRabbitCheck = (name: string | undefined): boolean => /coderabbit/i.test(name ?? "");

const nameOf = (c: CheckContext): string => c.name ?? c.context ?? "";

export function pendingChecks(contexts: readonly CheckContext[]): string[] {
  const names = contexts.flatMap((c) => (isRunning(c) && !isRabbitCheck(nameOf(c)) ? [nameOf(c)] : []));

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

/** The row's `ci` for GitHub's rollup `state`, recomputed without CodeRabbit's checks when the rollup is not green. */
export function ciOfChecks(state: string | undefined, contexts: readonly CheckContext[]): CiState {
  const github = ciFromRollup(state);

  if (github === "success" || github === "none" || !contexts.some((c) => isRabbitCheck(nameOf(c)))) return github;

  const others = contexts.filter((c) => !isRabbitCheck(nameOf(c)));

  // GitHub's rollup stays PENDING while anything runs, even beside a failure
  if (others.some(isRunning)) return "pending";

  if (failingChecks(others).length) return "failure";

  return others.length ? "success" : "none";
}
