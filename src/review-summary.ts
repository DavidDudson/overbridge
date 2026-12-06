import type { FindingOutcome } from "./history";
import type { Aggregate } from "./review-aggregate";

/**
 * The panel's result as one compact structure for the agent: the ranked findings with the ids a later `review outcome` names, the
 * coverage per reviewer and the exact next steps. Pure. `review aggregate` adds it to its output as `summary`, so the agent needs no second call.
 */

/** Findings listed in the summary; the rest are counted. The full list stays in `findings`. */
export const SUMMARY_TOP = 12;

export interface SummaryFinding {
  id: string;
  persona: string;
  severity: string;
  where: string;
  summary: string;
}

export interface CoverageRow {
  reviewer: string;
  status: string;
  found: number;
  kept: number;
  ms?: number;
}

export interface PanelSummary {
  /** Kept findings by severity. */
  counts: { changeRequested: number; nit: number; future: number };
  top: SummaryFinding[];
  /** Kept findings beyond `top`. */
  more: number;
  coverage: CoverageRow[];
  /** Reviewers that failed or returned nothing usable. */
  failed: string[];
  next: string[];
}

/** The parts of an aggregate the summary reads. */
export type SummaryAggregate = Pick<Aggregate, "tally" | "unparsed" | "copilotBodies"> & { findings: readonly Pick<Aggregate["findings"][number], "id" | "persona" | "severity" | "file" | "line" | "summary">[] };

export interface SummaryInput {
  dir: string;
  own: boolean;
  /** Copilot review bodies the command could not match to a line. */
  copilotBodies: number;
}

/** The compact summary of an aggregate. */
export function panelSummary(agg: SummaryAggregate, input: SummaryInput): PanelSummary {
  const count = (s: string) => agg.findings.filter((f) => f.severity === s).length;
  const counts = { changeRequested: count("change-requested"), nit: count("nit"), future: count("future") };
  const failed = agg.tally.filter((t) => t.status === "failed" || t.status === "timed-out").map((t) => t.name);

  const coverage = agg.tally.map((t): CoverageRow => {
    const row: CoverageRow = { reviewer: t.name, status: t.status ?? "ok", found: t.found.changeRequested + t.found.nit + t.found.future, kept: t.kept.changeRequested + t.kept.nit + t.kept.future };

    if (t.ms !== undefined) row.ms = t.ms;

    return row;
  });

  const fixable = agg.findings.filter((f) => f.severity !== "future");
  const next: string[] = [];

  if (failed.length) next.push(`rerun the reviewers that returned nothing usable (${failed.join(", ")}) once, then aggregate again`);

  if (agg.unparsed.length) next.push(`say which output did not parse: ${agg.unparsed.map((u) => u.file).join(", ")}`);

  if (agg.copilotBodies > 0) next.push("compare the Copilot review bodies with what is left (aggregate-cases.md)");
  next.push("triage for merge, not polish, then report once with ReportFindings");

  if (input.own && fixable.length) {
    next.push(`apply the small clear-cut fixes (apply.md), then: review outcome ${input.dir} --fixed <ids of the findings you fixed> --skipped <ids you left>`);
    next.push("run review mark once the fixes are committed");
  } else if (!input.own) next.push("report only: this is someone else's branch, edit and push nothing");
  else next.push("nothing to fix: run review mark");

  return { counts, top: agg.findings.slice(0, SUMMARY_TOP).map((f) => ({ id: f.id, persona: f.persona, severity: f.severity, where: `${f.file}:${f.line}`, summary: f.summary })), more: Math.max(0, agg.findings.length - SUMMARY_TOP), coverage, failed, next };
}

/** The outcomes to record, from the id lists a `review outcome` call gave. */
export type OutcomeSets = Partial<Record<Extract<FindingOutcome, "fixed" | "skipped" | "confirmed" | "contradicted">, string[]>>;
