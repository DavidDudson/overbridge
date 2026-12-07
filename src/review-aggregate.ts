import type { FindingOutcome, FindingRecord, ReviewerTally, ReviewRunStatus, SeverityCounts } from "./history";
import { findingId, findingRecord } from "./review-record";
import type { PanelSummary } from "./review-summary";
import { isBoolean, isNumber, isRecord, isString, type Json, type JsonObject } from "./util";

/**
 * `overbridge review aggregate <dir>`: the mechanical half of `mob-review`'s Step 4 and 5. It merges the persona outputs in
 * the plan's scratch folder, drops a `code-review` finding a persona already made and anything Copilot already said on
 * the same lines, drops the nits that are noise on someone else's code, ranks what is left and builds the coverage table.
 * What needs judgement stays with the model: whether two findings are the same problem, a change request with no concrete
 * production failure behind it, a finding another persona should have owned, and the stack check.
 */

export const Severity = { ChangeRequested: "change-requested", Nit: "nit", Future: "future" } as const;

export type Severity = (typeof Severity)[keyof typeof Severity];

const SEVERITIES: readonly Severity[] = [Severity.ChangeRequested, Severity.Nit, Severity.Future];

/** Two findings on one file this many lines apart count as the same spot. */
export const LINE_WINDOW = 3;

/** Personas whose nits are style, naming, comments, type tidy-ups or missing tests: dropped on someone else's code, where only what a user or production would notice stays. */
export const STYLE_PERSONAS: ReadonlySet<string> = new Set(["readability", "structure", "tests"]);

export const CODE_REVIEW = "code-review";

export interface Finding {
  severity: Severity;
  category: string;
  file: string;
  line: number;
  summary: string;
  detail: string;
  suggestion: string;
}

export interface PersonaResult {
  /** The persona's name without `persona-`; `code-review` for the built-in review. */
  name: string;
  inScope: boolean;
  findings: Finding[];
}

export interface RankedFinding extends Finding {
  persona: string;
}

/** A ranked finding as the aggregate reports it, with the `findingId` that history and a later `review outcome` name it by. */
export interface IdentifiedFinding extends RankedFinding {
  id: string;
}

/** The parts of `review plan`'s output the table needs. */
export interface PlanLike {
  personas: { name: string }[];
  skipped: { name: string; reason: string }[];
  codeReview: boolean;
  /** Epoch ms of the plan: the panel's start. */
  startedAt?: number;
  /** The effort `code-review` ran at; medium unless the plan says otherwise. */
  codeReviewEffort?: string;
}

export interface AggregateInput {
  /** The text of each persona output file, by file name. */
  outputs: { file: string; text: string; /** When the file was written: the reviewer's end. */ mtimeMs?: number }[];
  /** `copilot.jsonl`: one `{path,line,body}` object per line. */
  copilot: string;
  plan?: PlanLike;
  own: boolean;
}

export interface Unparsed {
  file: string;
  problem: string;
}

export interface Aggregate {
  findings: IdentifiedFinding[];
  table: string;
  /** The lines to print under the table. */
  notes: string[];
  unparsed: Unparsed[];
  dropped: { codeReview: number; copilot: Record<string, number>; style: Record<string, number> };
  /** Copilot review bodies, which carry no file and line: the model compares them with what is left. */
  copilotBodies: number;
  /** Each reviewer's counts before and after the filters, for the history record. */
  tally: ReviewerTally[];
  /** The compact structure for the agent (`review-summary.ts`); added by `review aggregate`, not by `aggregate`. */
  summary?: PanelSummary;
}

const DEFAULT_PREFIX = "persona-";

const nameOf = (persona: string) => (persona.startsWith(DEFAULT_PREFIX) ? persona.slice(DEFAULT_PREFIX.length) : persona);

/** The JSON in a persona's reply, tolerating the code fence a model sometimes adds despite being told not to. */
function parseJson(text: string): Json {
  const fenced = /^\s*```(?:json)?\s*([\s\S]*?)\s*```\s*$/.exec(text);

  return JSON.parse(fenced?.[1] ?? text);
}

const str = (o: JsonObject, key: string): string => (isString(o[key]) ? o[key] : "");

export interface ParsedResult {
  result?: PersonaResult;
  problems: string[];
}

/** One persona output; a message for what is wrong with it, with the findings that were fine. */
export function parseResult(file: string, text: string): ParsedResult {
  let raw: Json;

  try {
    raw = parseJson(text);
  } catch {
    return { problems: ["not valid JSON"] };
  }

  if (!isRecord(raw) || !isString(raw.persona) || !Array.isArray(raw.findings)) return { problems: ["expected {persona, inScope, findings}"] };
  const problems: string[] = [];
  const findings: Finding[] = [];

  for (const [i, f] of raw.findings.entries()) {
    const severity = isRecord(f) ? SEVERITIES.find((s) => s === f.severity) : undefined;

    if (!isRecord(f) || severity === undefined) {
      problems.push(`finding ${i + 1}: severity must be one of ${SEVERITIES.join(", ")}`);
      continue;
    }

    findings.push({ severity, category: str(f, "category"), file: str(f, "file"), line: isNumber(f.line) ? f.line : 0, summary: str(f, "summary"), detail: str(f, "detail"), suggestion: str(f, "suggestion") });
  }

  const result: PersonaResult = { name: nameOf(raw.persona) || nameOf(file.replace(/\.json$/, "")), inScope: isBoolean(raw.inScope) ? raw.inScope : true, findings };

  return { result, problems };
}

export interface CopilotComment {
  path: string;
  line: number;
}

export interface ParsedCopilot {
  inline: CopilotComment[];
  bodies: number;
}

/** The inline Copilot comments (those with a file and line) and how many review bodies there were. */
export function parseCopilot(text: string): ParsedCopilot {
  const inline: CopilotComment[] = [];
  let bodies = 0;

  for (const line of text.split("\n").filter((l) => l.trim() !== "")) {
    try {
      const c = parseJson(line);

      if (!isRecord(c)) continue;

      if (isString(c.path) && isNumber(c.line)) inline.push({ path: c.path, line: c.line });
      else bodies += 1;
    } catch {
      // a line that is not JSON is not a comment
    }
  }

  return { inline, bodies };
}

const near = (a: number, b: number) => Math.abs(a - b) <= LINE_WINDOW;

const bump = (counts: Record<string, number>, key: string) => {
  counts[key] = (counts[key] ?? 0) + 1;
};

/** Merge, filter and rank. See the file comment for what is and is not decided here. */
export function aggregate(input: AggregateInput): Aggregate {
  const unparsed: Unparsed[] = [];
  const results: PersonaResult[] = [];
  const endedAt = new Map<string, number>();
  const recs = new Map<string, FindingRecord[]>();
  const record = (persona: string, f: Finding, outcome: FindingOutcome) => recs.set(persona, [...(recs.get(persona) ?? []), findingRecord({ persona, ...f }, outcome)]);

  for (const { file, text, mtimeMs } of input.outputs) {
    const { result, problems } = parseResult(file, text);

    if (!result) unparsed.push({ file, problem: problems.join("; ") });
    else {
      results.push(result);

      if (mtimeMs !== undefined) endedAt.set(result.name, mtimeMs);

      for (const problem of problems) unparsed.push({ file, problem });
    }
  }


  const dropped: Aggregate["dropped"] = { codeReview: 0, copilot: {}, style: {} };
  const { inline, bodies } = parseCopilot(input.copilot);
  const kept: IdentifiedFinding[] = [];

  // what filters a finding out on its own: a Copilot comment near it (a blocking finding stays), or a style nit on someone else's code
  const filter = (persona: string, f: Finding): "copilot" | "style" | undefined => {
    if (f.severity !== Severity.ChangeRequested && inline.some((c) => c.path === f.file && near(c.line, f.line))) return "copilot";

    return !input.own && f.severity === Severity.Nit && STYLE_PERSONAS.has(persona) ? "style" : undefined;
  };

  // persona findings first: code-review is deduped only against the ones that survive
  const survivors: Finding[] = [];

  for (const r of results.filter((x) => x.name !== CODE_REVIEW)) {
    for (const f of r.findings) {
      const why = filter(r.name, f);

      if (why) {
        bump(dropped[why], r.name);
        record(r.name, f, why === "copilot" ? "copilot-duplicate" : "style-dropped");
      } else {
        survivors.push(f);
        kept.push({ ...f, persona: r.name, id: findingId(r.name, f.severity, f.file, f.line) });
        record(r.name, f, "open");
      }
    }
  }

  const sev = (s: Severity) => SEVERITIES.indexOf(s);

  for (const r of results.filter((x) => x.name === CODE_REVIEW)) {
    for (const f of r.findings) {
      // a nearby persona finding of the same or higher severity already says it; a nit never hides a defect
      if (survivors.some((p) => p.file === f.file && near(p.line, f.line) && sev(p.severity) <= sev(f.severity))) {
        dropped.codeReview += 1;
        record(r.name, f, "duplicate");
        continue;
      }

      const why = filter(r.name, f);

      if (why) {
        bump(dropped[why], r.name);
        record(r.name, f, why === "copilot" ? "copilot-duplicate" : "style-dropped");
      } else {
        kept.push({ ...f, persona: r.name, id: findingId(r.name, f.severity, f.file, f.line) });
        record(r.name, f, "open");
      }
    }
  }

  const order = [...(input.plan?.personas.map((p) => p.name) ?? []), CODE_REVIEW];
  const rank = (p: string) => (order.includes(p) ? order.indexOf(p) : order.length);

  const findings = kept.toSorted(
    (a, b) => SEVERITIES.indexOf(a.severity) - SEVERITIES.indexOf(b.severity) || rank(a.persona) - rank(b.persona) || a.persona.localeCompare(b.persona) || a.file.localeCompare(b.file) || a.line - b.line,
  );

  return { findings, table: table(input.plan, results, findings, unparsed), notes: notes(dropped), unparsed, dropped, copilotBodies: bodies, tally: tallies(input.plan, results, findings, endedAt, recs) };
}

const severityCounts = (severities: readonly Severity[]): SeverityCounts => ({
  changeRequested: severities.filter((s) => s === Severity.ChangeRequested).length,
  nit: severities.filter((s) => s === Severity.Nit).length,
  future: severities.filter((s) => s === Severity.Future).length,
});

function tallies(plan: PlanLike | undefined, results: readonly PersonaResult[], kept: readonly RankedFinding[], endedAt: ReadonlyMap<string, number>, recs: ReadonlyMap<string, FindingRecord[]>): ReviewerTally[] {
  const started = plan?.startedAt;

  const tallied = results.map((r): ReviewerTally => {
    const t: ReviewerTally = {
      name: r.name,
      inScope: r.inScope,
      found: severityCounts(r.findings.map((f) => f.severity)),
      kept: severityCounts(kept.flatMap((f) => (f.persona === r.name ? [f.severity] : []))),
      status: r.inScope ? "ok" : "skipped",
    };

    const end = endedAt.get(r.name);

    if (started !== undefined && end !== undefined && end >= started) {
      t.startedAt = started;
      t.endedAt = end;
      t.ms = end - started;
    }

    if (r.name === CODE_REVIEW) t.effort = plan?.codeReviewEffort ?? "medium";

    const findings = recs.get(r.name);

    if (findings?.length) t.findings = findings;

    return t;
  });

  // a reviewer the plan chose that left no usable result: it ran and failed, which a hit rate must not read as a clean run
  const planned = [...(plan?.personas.map((p) => p.name) ?? []), ...(plan?.codeReview === false ? [] : plan ? [CODE_REVIEW] : [])];
  const missing = planned.filter((n) => !results.some((r) => r.name === n));

  const failed = (name: string): ReviewerTally => {
    const t: ReviewerTally = { name, inScope: true, found: severityCounts([]), kept: severityCounts([]), status: "failed" satisfies ReviewRunStatus };

    if (name === CODE_REVIEW) t.effort = plan?.codeReviewEffort ?? "medium";

    return t;
  };

  return [...tallied, ...missing.map(failed)];
}

const total = (counts: Record<string, number>) => Object.values(counts).reduce((a, b) => a + b, 0);

const byPersona = (counts: Record<string, number>) =>
  Object.entries(counts)
    .map(([name, n]) => `${name}: ${n}`)
    .join(", ");

function notes(dropped: Aggregate["dropped"]): string[] {
  const out: string[] = [];
  const copilot = total(dropped.copilot);
  const style = total(dropped.style);

  if (copilot > 0) out.push(`Dropped ${copilot} findings Copilot already raised (${byPersona(dropped.copilot)}).`);

  if (dropped.codeReview > 0) out.push(`Dropped ${dropped.codeReview} code-review findings a persona already made.`);

  if (style > 0) out.push(`Dropped ${style} style nits on someone else's code (${byPersona(dropped.style)}).`);

  return out;
}

const count = (findings: readonly RankedFinding[], persona: string, severity: Severity) => findings.filter((f) => f.persona === persona && f.severity === severity).length;

/** The coverage table: one row per persona that ran or was skipped, counts after the filters. */
function table(plan: PlanLike | undefined, results: readonly PersonaResult[], findings: readonly RankedFinding[], unparsed: readonly Unparsed[]): string {
  const planned = plan?.personas.map((p) => p.name) ?? results.flatMap((r) => (r.name === CODE_REVIEW ? [] : [r.name]));
  const ran = plan?.codeReview === false ? planned : [...planned, CODE_REVIEW];
  const strays = results.flatMap((r) => (ran.includes(r.name) ? [] : [r.name]));
  const rows: string[][] = [["Persona", "CR", "Nit", "Future", "Status"]];

  for (const name of [...ran, ...strays]) {
    const result = results.find((r) => r.name === name);

    const status = !result
      ? unparsed.some((u) => nameOf(u.file.replace(/\.json$/, "")) === name)
        ? "unparsed"
        : "no result"
      : !result.inScope
        ? "ran (inScope:false)"
        : name === CODE_REVIEW
          ? "ran (medium)"
          : result.findings.length === 0
            ? "ran (clean)"
            : "ran";

    rows.push([name, ...SEVERITIES.map((s) => String(count(findings, name, s))), status]);
  }

  for (const s of plan?.skipped ?? []) rows.push([s.name, "—", "—", "—", `skipped (${s.reason})`]);
  const width = Math.max(...rows.map((r) => r[0]?.length ?? 0));

  return rows.map(([name = "", cr = "", nit = "", future = "", status = ""]) => `${name.padEnd(width)}  ${cr.padStart(2)}  ${nit.padStart(3)}  ${future.padStart(6)}   ${status}`).join("\n");
}
