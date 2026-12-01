import { type HeldFinding } from "./review-held";
import { Severity } from "./review-aggregate";
import { dim, fit } from "./term";

const RED = "\x1b[31m";
const YELLOW = "\x1b[33m";
const RESET = "\x1b[0m";

const TIER: Record<Severity, { label: string; color: string }> = {
  [Severity.ChangeRequested]: { label: "change", color: RED },
  [Severity.Nit]: { label: "nit", color: YELLOW },
  [Severity.Future]: { label: "later", color: "" },
};

/** The held findings of one file as rows for the diff viewer: ◆ when the finding will be sent, ◇ when it was toggled off. */
export function findingRows(findings: readonly HeldFinding[], path: string, width: number): string[] {
  return findings
    .filter((f) => f.file === path)
    .toSorted((a, b) => a.line - b.line)
    .map((f) => {
      const tier = TIER[f.severity];
      const text = `${f.keep ? "◆" : "◇"} L${f.line} ${tier.label}: ${f.summary}`;

      return f.keep ? `${tier.color}${fit(text, width)}${tier.color ? RESET : ""}` : dim(fit(text, width));
    });
}

/** A file's list label with how many held findings are on it, so the file list shows where the feedback is. */
export const labelWithFindings = (label: string, findings: readonly HeldFinding[], path: string): string => {
  const n = findings.filter((f) => f.file === path).length;

  return n ? `${label} ◆${n}` : label;
};
