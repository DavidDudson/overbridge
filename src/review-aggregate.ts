import type { FindingOutcome, FindingRecord, ReviewerTally, ReviewRunStatus, SeverityCounts } from "./history";
import { CODERABBIT } from "./coderabbit";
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

/** Reviewers that are not personas: each is deduped against the findings that survive before it. */
const EXTERNAL: readonly string[] = [CODE_REVIEW, CODERABBIT];

/** What a reviewer that is not a persona may say about its own run: why it left no findings. */
const RUN_STATUSES = ["ok", "failed", "timed-out", "skipped"] as const;

export interface PersonaResult {
  /** The persona's name without `persona-`; `code-review` for the built-in review, `coderabbit-cli` for the CodeRabbit CLI. */
  name: string;
  inScope: boolean;
  findings: Finding[];
  /** The reviewer's own account of its run, when it gives one (`review coderabbit` does): a non-`ok` status is not a clean run. */
  status?: (typeof RUN_STATUSES)[number];
  reason?: string;
  /** The reviewer's wall time in ms, when it measured it. */
  ms?: number;
}

export interface RankedFinding extends Finding {
  persona: string;
}

/** A ranked finding as the aggregate reports it, with the `findingId` that history and a later `review outcome` name it by. */
export interface IdentifiedFinding extends RankedFinding {
  id: string;
  reviewers?: string[];
}

/** The parts of `review plan`'s output the table needs. */
export interface PlanLike {
  personas: { name: string }[];
  skipped: { name: string; reason: string }[];
  codeReview: boolean;
  /** `coderabbit-cli` is part of the panel. Absent in a plan from before it existed. */
  coderabbit?: boolean;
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
  dropped: { codeReview: number; coderabbit?: number; copilot: Record<string, number>; style: Record<string, number> };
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
  const status = RUN_STATUSES.find((s) => s === raw.status);

  if (status) result.status = status;

  if (isString(raw.reason) && raw.reason) result.reason = raw.reason;

  if (isNumber(raw.ms)) result.ms = raw.ms;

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

export const SIMILAR_LINE_WINDOW = 8;

export const SIMILAR_SHARE = 0.6;

export const SIMILAR_MIN_SHARED = 3;

const STOP_WORDS: ReadonlySet<string> = new Set(["the", "and", "for", "this", "that", "with", "from", "into", "when", "not", "are", "but", "can", "has", "have", "its", "than", "then", "there", "which", "will", "would", "should", "could", "may", "might", "only", "also", "here", "one", "any", "all", "use", "uses", "used", "using", "via", "per", "out"]);

export const summaryWords = (text: string): ReadonlySet<string> =>
  new Set(
    text
      .toLowerCase()
      .split(/[^a-z0-9_$]+/)
      .filter((w) => w.length >= 3 && !STOP_WORDS.has(w)),
  );

const squash = (text: string) => text.toLowerCase().replace(/\s+/g, " ").trim();

export function similarText(a: string, b: string): boolean {
  const wa = summaryWords(a);
  const wb = summaryWords(b);

  if (squash(a) === squash(b)) {
    return true;
  }

  if (wa.size === 0 || wb.size === 0) {
    return false;
  }

  const shorter = Math.min(wa.size, wb.size);
  const shared = [...wa].filter((w) => wb.has(w)).length;

  return shared >= SIMILAR_MIN_SHARED && shared / shorter >= SIMILAR_SHARE;
}

export const sameProblem = (a: Finding, b: Finding): boolean => a.file === b.file && Math.abs(a.line - b.line) <= SIMILAR_LINE_WINDOW && similarText(a.summary, b.summary);

const bump = (counts: Record<string, number>, key: string) => {
  counts[key] = (counts[key] ?? 0) + 1;
};

interface Candidate {
  persona: string;
  finding: Finding;
}

interface Group {
  lead: Candidate;
  members: Candidate[];
}

/** A tests finding and a behaviour finding on the same code stay side by side (aggregate.md, triage). */
const BEHAVIOUR_PERSONAS: ReadonlySet<string> = new Set(["failure-paths", "ui-input"]);

const testsVersusBehaviour = (a: string, b: string) => (a === "tests" && BEHAVIOUR_PERSONAS.has(b)) || (b === "tests" && BEHAVIOUR_PERSONAS.has(a));

function groupProblems(candidates: readonly Candidate[], rank: (persona: string) => number): Group[] {
  const sorted = candidates.toSorted(
    (a, b) => SEVERITIES.indexOf(a.finding.severity) - SEVERITIES.indexOf(b.finding.severity) || rank(a.persona) - rank(b.persona) || a.persona.localeCompare(b.persona) || a.finding.file.localeCompare(b.finding.file) || a.finding.line - b.finding.line,
  );

  return sorted.reduce<Group[]>((groups, c) => {
    const hit = groups.find((g) => !g.members.some((m) => m.persona === c.persona) && !testsVersusBehaviour(g.lead.persona, c.persona) && sameProblem(g.lead.finding, c.finding));

    if (hit) {
      hit.members.push(c);
    } else {
      groups.push({ lead: c, members: [c] });
    }

    return groups;
  }, []);
}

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


  const dropped: Aggregate["dropped"] = { codeReview: 0, coderabbit: 0, copilot: {}, style: {} };
  const { inline, bodies } = parseCopilot(input.copilot);
  const order = [...(input.plan?.personas.map((p) => p.name) ?? []), ...EXTERNAL];
  const rank = (p: string) => (order.includes(p) ? order.indexOf(p) : order.length);

  // what filters a finding out on its own: a Copilot comment near it (a blocking finding stays), or a style nit on someone else's code
  const filter = (persona: string, f: Finding): "copilot" | "style" | undefined => {
    if (f.severity !== Severity.ChangeRequested && inline.some((c) => c.path === f.file && near(c.line, f.line))) return "copilot";

    return !input.own && f.severity === Severity.Nit && STYLE_PERSONAS.has(persona) ? "style" : undefined;
  };

  // persona findings first: code-review is deduped only against the ones that survive
  const personaResults = results.filter((x) => !EXTERNAL.includes(x.name));
  const judged = personaResults.flatMap((r) => r.findings.map((f): Candidate & { why: "copilot" | "style" | undefined } => ({ persona: r.name, finding: f, why: filter(r.name, f) })));
  const groups = groupProblems(judged.filter((c) => c.why === undefined), rank);
  const leadOf = new Map<Finding, Group>(groups.flatMap((g) => g.members.map((m): [Finding, Group] => [m.finding, g])));

  for (const c of judged) {
    if (c.why) {
      bump(dropped[c.why], c.persona);
      record(c.persona, c.finding, c.why === "copilot" ? "copilot-duplicate" : "style-dropped");
    } else {
      record(c.persona, c.finding, leadOf.get(c.finding)?.lead.finding === c.finding ? "open" : "duplicate");
    }
  }

  const kept: { persona: string; finding: Finding; reviewers: string[] }[] = groups.map((g) => ({ persona: g.lead.persona, finding: g.lead.finding, reviewers: g.members.map((m) => m.persona) }));
  const survivors: { finding: Finding; reviewers: string[] }[] = [...kept];
  const sev = (s: Severity) => SEVERITIES.indexOf(s);

  // code-review, then CodeRabbit: each is deduped against the personas' survivors and those of the external reviewer before it
  for (const name of EXTERNAL) {
    for (const r of results.filter((x) => x.name === name)) {
      const own: { finding: Finding; reviewers: string[] }[] = [];

      for (const f of r.findings) {
        // a nearby finding of the same or higher severity already says it; a nit never hides a defect
        const said = survivors.find((p) => p.finding.file === f.file && (near(p.finding.line, f.line) || sameProblem(p.finding, f)) && sev(p.finding.severity) <= sev(f.severity));

        if (said) {
          if (name === CODE_REVIEW) dropped.codeReview += 1;
          else dropped.coderabbit = (dropped.coderabbit ?? 0) + 1;

          if (!said.reviewers.includes(r.name)) {
            said.reviewers.push(r.name);
          }

          record(r.name, f, "duplicate");
          continue;
        }

        const why = filter(r.name, f);

        if (why) {
          bump(dropped[why], r.name);
          record(r.name, f, why === "copilot" ? "copilot-duplicate" : "style-dropped");
        } else {
          const entry = { finding: f, reviewers: [r.name] };
          own.push(entry);
          kept.push({ persona: r.name, ...entry });
          record(r.name, f, "open");
        }
      }

      survivors.push(...own);
    }
  }

  const findings = kept
    .map(({ persona, finding: f, reviewers }): IdentifiedFinding => {
      const ranked: IdentifiedFinding = { ...f, persona, id: findingId(persona, f.severity, f.file, f.line) };

      if (reviewers.length > 1) {
        ranked.reviewers = [...reviewers];
      }

      return ranked;
    })
    .toSorted((a, b) => SEVERITIES.indexOf(a.severity) - SEVERITIES.indexOf(b.severity) || rank(a.persona) - rank(b.persona) || a.persona.localeCompare(b.persona) || a.file.localeCompare(b.file) || a.line - b.line);

  return { findings, table: table(input.plan, results, findings, unparsed), notes: notes(dropped, findings), unparsed, dropped, copilotBodies: bodies, tally: tallies(input.plan, results, findings, endedAt, recs) };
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
      status: r.status ?? (r.inScope ? "ok" : "skipped"),
    };

    if (r.ms !== undefined) t.ms = r.ms;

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
  const planned = [...(plan?.personas.map((p) => p.name) ?? []), ...(plan?.codeReview === false ? [] : plan ? [CODE_REVIEW] : []), ...(plan?.coderabbit ? [CODERABBIT] : [])];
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

function notes(dropped: Aggregate["dropped"], findings: readonly IdentifiedFinding[]): string[] {
  const out: string[] = [];
  const copilot = total(dropped.copilot);
  const style = total(dropped.style);

  if (copilot > 0) out.push(`Dropped ${copilot} findings Copilot already raised (${byPersona(dropped.copilot)}).`);

  if (dropped.codeReview > 0) out.push(`Dropped ${dropped.codeReview} code-review findings a persona already made.`);

  if ((dropped.coderabbit ?? 0) > 0) out.push(`Dropped ${dropped.coderabbit} coderabbit-cli findings another reviewer already made.`);

  if (style > 0) out.push(`Dropped ${style} style nits on someone else's code (${byPersona(dropped.style)}).`);
  const merged = findings.filter((f) => (f.reviewers?.length ?? 0) > 1);

  if (merged.length > 0) {
    out.push(`Merged ${merged.length} findings raised by more than one reviewer (${merged.map((f) => f.reviewers?.join(" + ")).join(", ")}).`);
  }

  return out;
}

const count = (findings: readonly RankedFinding[], persona: string, severity: Severity) => findings.filter((f) => f.persona === persona && f.severity === severity).length;

/** The coverage table: one row per persona that ran or was skipped, counts after the filters. */
function table(plan: PlanLike | undefined, results: readonly PersonaResult[], findings: readonly RankedFinding[], unparsed: readonly Unparsed[]): string {
  const planned = plan?.personas.map((p) => p.name) ?? results.flatMap((r) => (EXTERNAL.includes(r.name) ? [] : [r.name]));
  const ran = [...planned, ...(plan?.codeReview === false ? [] : [CODE_REVIEW]), ...(plan?.coderabbit || (!plan && results.some((r) => r.name === CODERABBIT)) ? [CODERABBIT] : [])];
  const strays = results.flatMap((r) => (ran.includes(r.name) ? [] : [r.name]));
  const rows: string[][] = [["Persona", "CR", "Nit", "Future", "Status"]];

  for (const name of [...ran, ...strays]) {
    const result = results.find((r) => r.name === name);

    const status = !result
      ? unparsed.some((u) => nameOf(u.file.replace(/\.json$/, "")) === name)
        ? "unparsed"
        : "no result"
      : result.status === "skipped"
        ? `skipped (${result.reason ?? "no reason given"})`
        : result.status === "timed-out"
          ? `timed out (${result.reason ?? "no result"})`
          : result.status === "failed"
            ? `failed (${result.reason ?? "no reason given"})`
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
