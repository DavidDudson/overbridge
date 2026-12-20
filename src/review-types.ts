export const Severity = { ChangeRequested: "change-requested", Nit: "nit", Future: "future" } as const;

export type Severity = (typeof Severity)[keyof typeof Severity];

interface Finding {
  severity: Severity;
  category: string;
  file: string;
  line: number;
  summary: string;
  detail: string;
  suggestion: string;
}

export interface RankedFinding extends Finding {
  persona: string;
}
