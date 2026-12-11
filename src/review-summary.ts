import type { FindingOutcome } from "./history";
import { type Aggregate, LINE_WINDOW, Severity } from "./review-aggregate";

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
  reviewers?: string[];
}

export interface NitLine {
  reviewer: string;
  count: number;
  ids: string[];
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
  nits: NitLine[];
  apply: string[];
  coverage: CoverageRow[];
  /** Reviewers that failed or returned nothing usable. */
  failed: string[];
  next: string[];
}

/** The parts of an aggregate the summary reads. */
export type SummaryAggregate = Pick<Aggregate, "tally" | "unparsed" | "copilotBodies"> & { findings: readonly Pick<Aggregate["findings"][number], "id" | "persona" | "severity" | "file" | "line" | "summary" | "reviewers">[] };

export interface SummaryInput {
  dir: string;
  own: boolean;
  /** Copilot review bodies the command could not match to a line. */
  copilotBodies: number;
}

type SummarySource = SummaryAggregate["findings"][number];

export function nitLines(findings: readonly SummarySource[]): NitLine[] {
  const nits = findings.filter((f) => f.severity === Severity.Nit);
  const namesOf = (f: SummarySource) => f.reviewers ?? [f.persona];
  const reviewers = [...new Set(nits.flatMap(namesOf))];

  return reviewers.map((reviewer) => {
    const ids = nits.flatMap((f) => (namesOf(f).includes(reviewer) ? [f.id] : []));

    return { reviewer, count: ids.length, ids };
  });
}

export function applicable(findings: readonly SummarySource[]): string[] {
  const blocking = findings.filter((f) => f.severity === Severity.ChangeRequested);
  const besideBlocking = (f: SummarySource) => blocking.some((b) => b.file === f.file && Math.abs(b.line - f.line) <= LINE_WINDOW);

  return findings.flatMap((f) => (f.severity === Severity.ChangeRequested || (f.severity === Severity.Nit && besideBlocking(f)) ? [f.id] : []));
}

function summaryFinding(f: SummarySource): SummaryFinding {
  const row: SummaryFinding = { id: f.id, persona: f.persona, severity: f.severity, where: `${f.file}:${f.line}`, summary: f.summary };

  if (f.reviewers && f.reviewers.length > 1) {
    row.reviewers = [...f.reviewers];
  }

  return row;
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

  const ranked = agg.findings.filter((f) => f.severity !== Severity.Nit);
  const apply = applicable(agg.findings);
  const next: string[] = [];

  if (failed.length) next.push(`rerun the reviewers that returned nothing usable (${failed.join(", ")}) once, then aggregate again`);

  if (agg.unparsed.length) next.push(`say which output did not parse: ${agg.unparsed.map((u) => u.file).join(", ")}`);

  if (agg.copilotBodies > 0) next.push("compare the Copilot review bodies with what is left (aggregate-cases.md)");
  next.push("triage for merge, not polish, then report once with ReportFindings");

  if (input.own && apply.length) {
    next.push(`apply the small clear-cut fixes among \`apply\` only (apply.md; a nit with no change request at its spot is never applied), then: review outcome ${input.dir} --fixed <ids of the findings you fixed> --skipped <ids you left>`);
    next.push("run review mark once the fixes are committed");
  } else if (!input.own) next.push("report only: this is someone else's branch, edit and push nothing");
  else if (agg.findings.length === 0) {
    next.push("no findings: run review mark");
  } else {
    next.push(`nothing to apply: review outcome ${input.dir} --skipped <every id>, then run review mark`);
  }

  return { counts, top: ranked.slice(0, SUMMARY_TOP).map(summaryFinding), more: Math.max(0, ranked.length - SUMMARY_TOP), nits: nitLines(agg.findings), apply, coverage, failed, next };
}

/** The outcomes to record, from the id lists a `review outcome` call gave. */
export type OutcomeSets = Partial<Record<Extract<FindingOutcome, "fixed" | "skipped" | "confirmed" | "contradicted">, string[]>>;
