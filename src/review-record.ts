import { type FindingOutcome, type FindingRecord, redactCommand } from "./history";

/**
 * What history keeps of a finding. The report's summary line is the only free text, and it is cut and blanked here: code in
 * fences or backticks, and anything `redactCommand` treats as a secret, never reaches the record. The detail, the suggestion and the diff are not kept.
 */

/** A summary is kept to this many characters. */
export const SUMMARY_MAX_CHARS = 160;

/** Code spans longer than this are dropped from a summary; short ones are identifiers and stay. */
const CODE_SPAN_MAX = 40;

/** The summary line as history keeps it: single line, code blocks and long code spans removed, secrets blanked, cut. */
export function redactSummary(text: string): string {
  const noCode = text
    .replace(/```[\s\S]*?(?:```|$)/g, "…")
    .replace(/`([^`\n]*)`/g, (whole, inner: string) => (inner.length > CODE_SPAN_MAX ? "…" : whole));

  const clean = redactCommand(noCode);

  return clean.length > SUMMARY_MAX_CHARS ? `${clean.slice(0, SUMMARY_MAX_CHARS - 1)}…` : clean;
}

/** FNV-1a, 32 bits, as 8 hex digits: enough to tell one reviewer's findings apart, with no dependency. */
function fnv(text: string): string {
  let h = 0x811c9dc5;

  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }

  return h.toString(16).padStart(8, "0");
}

/** A finding's id: stable across a rerun of the same reviewer over the same lines, so an outcome can name it. */
export const findingId = (persona: string, severity: string, file: string, line: number): string => fnv(`${persona}\0${severity}\0${file}\0${line}`);

export interface FindingInput {
  persona: string;
  severity: string;
  category: string;
  file: string;
  line: number;
  summary: string;
}

/** The history record of one finding with its outcome. */
export function findingRecord(f: FindingInput, outcome: FindingOutcome): FindingRecord {
  return { id: findingId(f.persona, f.severity, f.file, f.line), severity: f.severity, category: f.category.slice(0, 60), file: f.file, line: f.line, summary: redactSummary(f.summary), outcome };
}
