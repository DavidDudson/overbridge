import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, numberField, stringField, type JsonValue } from "./json";
import { metaDir } from "./paths";
import { Severity, type RankedFinding } from "./review-aggregate";

/**
 * Review feedback prepared for someone else's PR and held until the user posts it (`<meta>/review-held/<ws>.json`).
 * Nothing here talks to GitHub: `review post` reads it, and only after the user chose what to send.
 */

export interface HeldFinding {
  /** Stable within one hold: its position when held. */
  id: number;
  severity: Severity;
  persona: string;
  file: string;
  line: number;
  summary: string;
  detail: string;
  suggestion: string;
  /** Whether `review post` sends it. The user toggles this. */
  keep: boolean;
}

export interface Held {
  slug: string;
  pr: number;
  /** The PR head commit the findings were prepared for. */
  head: string;
  /** When the findings were held (ISO). */
  at: string;
  /** The panel's overall take, as the review's top-level comment. */
  summary: string;
  findings: HeldFinding[];
}

/** The key a review request goes by in `State.reviewDismissed` and when matching a request to its environment. */
export const reviewKey = (slug: string, pr: number): string => `${slug.toLowerCase()}#${pr}`;

export const heldPath = (ws: string) => join(metaDir(), "review-held", `${ws}.json`);

/** Whether a finding is sent by default: what must change and nits, never ideas for later. */
export const keptByDefault = (s: Severity): boolean => s !== Severity.Future;

export function holdFindings(findings: readonly RankedFinding[], ctx: { slug: string; pr: number; head: string; at: string; summary: string }): Held {
  return {
    ...ctx,
    findings: findings.map((f, i) => ({
      id: i,
      severity: f.severity,
      persona: f.persona,
      file: f.file,
      line: f.line,
      summary: f.summary,
      detail: f.detail,
      suggestion: f.suggestion,
      keep: keptByDefault(f.severity),
    })),
  };
}

const TIER: Record<Severity, string> = { [Severity.ChangeRequested]: "Change requested", [Severity.Nit]: "Nit", [Severity.Future]: "Later" };

/** The review comment text GitHub shows for `f`. */
export function commentBody(f: HeldFinding): string {
  const parts = [`**${TIER[f.severity]}** · ${f.summary}`, f.detail.trim(), f.suggestion.trim() ? `Suggestion: ${f.suggestion.trim()}` : ""];

  return parts.filter(Boolean).join("\n\n");
}

/** `held` with the findings in `ids` flipped, or every finding set to `keep` when `ids` is `"all"`. */
export function toggled(held: Held, ids: readonly number[] | "all", keep?: boolean): Held {
  const every = ids === "all";
  const target = every ? (keep ?? !held.findings.every((f) => f.keep)) : undefined;

  return { ...held, findings: held.findings.map((f) => (every ? { ...f, keep: target! } : ids.includes(f.id) ? { ...f, keep: keep ?? !f.keep } : f)) };
}

export const keptFindings = (held: Held): HeldFinding[] => held.findings.filter((f) => f.keep);

const num = (o: Parameters<typeof numberField>[0], k: string): number => numberField(o, k) ?? 0;
const text = (o: Parameters<typeof stringField>[0], k: string): string => stringField(o, k) ?? "";

const SEVERITIES: readonly Severity[] = Object.values(Severity);

const severityOf = (s: string): Severity | undefined => SEVERITIES.find((v) => v === s);

/** A held file's text, or undefined when it is not a held review. */
export function parseHeld(raw: string): Held | undefined {
  let json: JsonValue;

  try {
    json = JSON.parse(raw);
  } catch {
    return undefined;
  }

  if (!isJsonObject(json) || !Array.isArray(json.findings) || !text(json, "slug") || !num(json, "pr")) return undefined;

  const findings = json.findings.flatMap((f): HeldFinding[] => {
    const severity = isJsonObject(f) ? severityOf(text(f, "severity")) : undefined;

    if (!isJsonObject(f) || !severity) return [];

    return [{ id: num(f, "id"), severity, persona: text(f, "persona"), file: text(f, "file"), line: num(f, "line"), summary: text(f, "summary"), detail: text(f, "detail"), suggestion: text(f, "suggestion"), keep: f.keep === true }];
  });

  return { slug: text(json, "slug"), pr: num(json, "pr"), head: text(json, "head"), at: text(json, "at"), summary: text(json, "summary"), findings };
}

export function readHeld(ws: string): Held | undefined {
  try {
    return parseHeld(readFileSync(heldPath(ws), "utf8"));
  } catch {
    return undefined;
  }
}

export function writeHeld(ws: string, held: Held) {
  mkdirSync(join(metaDir(), "review-held"), { recursive: true });
  const tmp = `${heldPath(ws)}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(held, null, 2) + "\n", { mode: 0o600 });
  renameSync(tmp, heldPath(ws));
}
