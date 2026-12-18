import { isJsonObject, isJsonString, type JsonObject, type JsonValue, numberField, stringField } from "./json";
import { findingId } from "./review-record";

/**
 * Review findings from every source (the mob-review panel, CodeRabbit, Copilot, other bots) with their full text, what an agent did
 * with each (a disposition with a reason category) and which of them say the same thing (overlap). Pure: records in, rows and text out;
 * `findings-store.ts` is the disk and `findings-cmd.ts` the CLI.
 *
 * These records hold the reviewer's whole recommendation, which `history` deliberately never keeps, so they live in a store of their own.
 */

/** `coderabbit-cli` is CodeRabbit's CLI run as a panel reviewer; `coderabbit` is its PR bot. */
export const SOURCES = ["panel", "coderabbit-cli", "coderabbit", "copilot", "other-bot"] as const;

export type Source = (typeof SOURCES)[number];

export const FINDING_SEVERITIES = ["change-requested", "nit", "future", "unrated"] as const;

export type FindingSeverity = (typeof FINDING_SEVERITIES)[number];

/**
 * Why a finding was not acted on. Pick the most specific; `ignored` is the last resort and must say why nothing else fits.
 * `noise` marks the reasons that count against a reviewer's noise rate: `deferred-followup` and `needs-human` are not noise (the finding
 * was right, or is undecided), the rest cost the author time for nothing.
 */
export const REASONS = [
  { id: "incorrect-claim", noise: true, meaning: "the reviewer is factually wrong about what the code, language or library does" },
  { id: "misread-context", noise: true, meaning: "right in isolation, but it missed the surrounding code, a type, an invariant or a caller" },
  { id: "spec-conflict", noise: true, meaning: "contradicts the acceptance criteria, the issue or a decision the user made" },
  { id: "repo-convention", noise: true, meaning: "contradicts a documented convention of this repo (CLAUDE.md, lint config, an ADR)" },
  { id: "already-handled", noise: true, meaning: "handled elsewhere: an upstream guard, another layer, a test that exists" },
  { id: "out-of-scope", noise: true, meaning: "pre-existing or untouched code, or another item's work; not this change's to fix" },
  { id: "stale-knowledge", noise: true, meaning: "the reviewer used outdated knowledge of a library, language or API version" },
  { id: "tooling-false-positive", noise: true, meaning: "a linter or scanner the reviewer relayed is wrong about this code" },
  { id: "outdated", noise: true, meaning: "the code changed after the comment, so it no longer applies" },
  { id: "nitpick-style", noise: true, meaning: "style, naming or formatting with no effect on behaviour" },
  { id: "subjective-preference", noise: true, meaning: "a valid alternative, not a better one" },
  { id: "low-value", noise: true, meaning: "true but not worth the change: speculative, unreachable, micro-optimisation" },
  { id: "duplicate", noise: true, meaning: "the same issue as another finding (name it with duplicate-of)" },
  { id: "deferred-followup", noise: false, meaning: "right, but postponed on purpose with a tracked follow-up; name the item in the note" },
  { id: "needs-human", noise: false, meaning: "a judgement call left to the user; the finding stays undecided" },
  { id: "ignored", noise: true, meaning: "last resort: none of the above fits; the note must say why" },
] as const;

export type Reason = (typeof REASONS)[number]["id"];

export const REASON_IDS: readonly Reason[] = REASONS.map((r) => r.id);

const isNoiseReason = (r: Reason): boolean => REASONS.find((x) => x.id === r)?.noise ?? true;

const OUTCOMES = ["actioned", "not-actioned"] as const;

type DispositionOutcome = (typeof OUTCOMES)[number];

/** How an actioned finding was fixed: as the reviewer suggested, or with a different change. */
const FIX_KINDS = ["as-suggested", "different"] as const;

type FixKind = (typeof FIX_KINDS)[number];

/** A note is one line of justification. */
const NOTE_MAX = 240;

const NOTE_MIN = 8;

const IGNORED_NOTE_MIN = 24;

/** One finding as stored: where it is and the reviewer's whole text. */
export interface StoredFinding {
  kind: "finding";
  /** Stable for one reviewer, place and text; a panel's own `findingId` for a panel finding. */
  id: string;
  at: number;
  ws: string;
  source: Source;
  /** The persona (`code-review` for the built-in review) or the bot's login. */
  reviewer: string;
  repo?: string;
  pr?: number;
  branch?: string;
  /** The panel run (`ReviewRecord.run`), for a panel finding. */
  run?: string;
  /** The PR review thread's node id, for a bot finding: what `pr reply|resolve` take. */
  thread?: string;
  file: string;
  line: number;
  severity: FindingSeverity;
  /** The persona's category, or a bot's own tag (`potential issue`). */
  category: string;
  summary: string;
  /** The reviewer's full recommendation text. */
  recommendation: string;
  /** An agent-assigned key: findings sharing one are the same issue. */
  dedupeKey?: string;
}

/** What became of a finding. Names it by `id` or by its thread id. */
export interface Disposition {
  kind: "disposition";
  at: number;
  ws: string;
  id: string;
  outcome: DispositionOutcome;
  reason?: Reason;
  /** One line of justification. */
  note: string;
  fix?: FixKind;
  duplicateOf?: string;
  /** Who decided: `agent`, or `aggregate` for the panel's own filters. */
  by: string;
}

/** The agent says these findings are one issue. */
export interface FindingLink {
  kind: "finding-link";
  at: number;
  ws: string;
  ids: string[];
  key: string;
}

export type FindingsRecord = StoredFinding | Disposition | FindingLink;

export interface Resolved extends StoredFinding {
  disposition?: Disposition;
}

/** The source of a panel reviewer: CodeRabbit's CLI is its own source, every persona and `code-review` is `panel`. */
export const sourceOfReviewer = (name: string): Source => (name === "coderabbit-cli" ? "coderabbit-cli" : "panel");

// reading the store

export interface ResolvedStore {
  findings: Resolved[];
  links: FindingLink[];
}

/** The newest copy of each finding per workspace and id, dated by its first sighting, with the newest disposition made since, and the links. */
export function resolve(records: readonly FindingsRecord[], since = 0): ResolvedStore {
  const byId = new Map<string, StoredFinding>();
  const sorted = records.toSorted((a, b) => a.at - b.at);

  // the first sighting dates a finding, so a copy recorded again later never moves it past a decision already made
  for (const r of sorted) {
    if (r.kind !== "finding") continue;
    const key = `${r.ws}\0${r.id}`;

    byId.set(key, { ...r, at: byId.get(key)?.at ?? r.at });
  }

  const decided = new Map<string, Disposition[]>();

  for (const r of sorted) {
    if (r.kind !== "disposition") continue;
    const key = `${r.ws}\0${r.id}`;

    decided.set(key, [...(decided.get(key) ?? []), r]);
  }

  const findings = [...byId.values()].flatMap((f): Resolved[] => {
    if (f.at < since) return [];

    const mine = [...(decided.get(`${f.ws}\0${f.id}`) ?? []), ...(f.thread === undefined ? [] : (decided.get(`${f.ws}\0${f.thread}`) ?? []))].filter((d) => d.at >= f.at);
    const last = mine.toSorted((a, b) => a.at - b.at).at(-1);

    return [last ? { ...f, disposition: last } : f];
  });

  return { findings, links: sorted.filter((r): r is FindingLink => r.kind === "finding-link") };
}

// validating what an agent sends

const oneLine = (s: string) => s.replace(/\s+/g, " ").trim();

const REASON_HELP = `reason must be one of: ${REASON_IDS.join(", ")} (overbridge findings taxonomy explains each)`;

type DispositionResult = { ok: true; value: Disposition } | { ok: false; error: string };

/** The not-actioned reason a disposition carries, or why it is wrong; an actioned one takes none. */
function reasonFault(raw: JsonObject, outcome: Disposition["outcome"], reason: Reason | undefined, id: string, note: string): string | undefined {
  if (outcome === "actioned") {
    return raw.reason !== undefined && raw.reason !== "" ? `${id}: an actioned finding takes no reason, got ${JSON.stringify(raw.reason)}; use fix as-suggested|different if you want to say how` : undefined;
  }

  if (!reason) return `${id}: a not-actioned finding needs a reason; ${REASON_HELP}, got ${JSON.stringify(raw.reason ?? "")}`;

  if (reason === "ignored" && note.length < IGNORED_NOTE_MIN) return `${id}: ignored is the last resort; the note must say (at least ${IGNORED_NOTE_MIN} characters) why no more specific reason fits, or pick one that does`;

  return undefined;
}

/** The fix and duplicateOf of a disposition, set on `d`, or why they are wrong. */
function applyExtras(d: Disposition, raw: JsonObject, reason: Reason | undefined): string | undefined {
  if (raw.fix !== undefined) {
    const fix = FIX_KINDS.find((k) => k === raw.fix);

    if (!fix || d.outcome !== "actioned") return `${d.id}: fix is ${FIX_KINDS.join(" or ")} and goes with actioned, got ${JSON.stringify(raw.fix)}`;
    d.fix = fix;
  }

  const duplicateOf = stringField(raw, "duplicateOf")?.trim();

  if (!duplicateOf) return undefined;

  if (reason !== "duplicate") return `${d.id}: duplicateOf goes with reason duplicate`;
  d.duplicateOf = duplicateOf;

  return undefined;
}

/** The id, outcome and note checks of a disposition, with the error for the first that fails. */
function dispositionBasics(raw: JsonObject, id: string, outcome: Disposition["outcome"] | undefined, note: string): string | undefined {
  if (!id) return `a disposition needs an id (the finding's id or its thread id), got ${JSON.stringify(raw.id)}`;

  if (!outcome) return `${id}: outcome must be actioned or not-actioned, got ${JSON.stringify(raw.outcome)}`;

  if (note.length < NOTE_MIN) return `${id}: note is required, one line saying why (at least ${NOTE_MIN} characters), got ${JSON.stringify(raw.note ?? "")}`;

  if (note.length > NOTE_MAX) return `${id}: note is ${note.length} characters; keep it to one line of at most ${NOTE_MAX}`;

  return undefined;
}

/** A disposition from loose input, or why it is not one. `now` and `ws` are the caller's. */
export function dispositionFrom(raw: JsonValue, ws: string, now: number, by = "agent"): DispositionResult {
  if (!isJsonObject(raw)) return { ok: false, error: `expected an object like {"id":"a1b2c3d4","outcome":"not-actioned","reason":"incorrect-claim","note":"the call site already validates"}, got ${JSON.stringify(raw)}` };
  const id = (stringField(raw, "id") ?? "").trim();
  const outcome = OUTCOMES.find((o) => o === raw.outcome);
  const reason = REASON_IDS.find((r) => r === raw.reason);
  const note = oneLine(stringField(raw, "note") ?? "");
  const error = dispositionBasics(raw, id, outcome, note);

  if (error !== undefined || !outcome) return { ok: false, error: error ?? "" };
  const d: Disposition = { kind: "disposition", at: now, ws, id, outcome, note, by };
  const fault = reasonFault(raw, outcome, reason, id, note) ?? applyExtras(d, raw, reason);

  if (fault !== undefined) return { ok: false, error: fault };

  if (reason && outcome === "not-actioned") d.reason = reason;

  return { ok: true, value: d };
}

const str = (v: JsonValue | undefined, max: number) => (isJsonString(v) ? v.slice(0, max) : "");

const positive = (v: number | undefined): number | undefined => (v !== undefined && Number.isInteger(v) && v > 0 ? v : undefined);

/** A finding an agent adds by hand (a review-body comment, an outside-diff nitpick), or why it is not one. */
export function findingFrom(raw: JsonValue, ws: string, now: number): { ok: true; value: StoredFinding } | { ok: false; error: string } {
  if (!isJsonObject(raw)) return { ok: false, error: `expected an object like {"source":"coderabbit","reviewer":"coderabbitai[bot]","file":"src/a.ts","line":12,"severity":"nit","summary":"...","recommendation":"..."}, got ${JSON.stringify(raw)}` };
  const source = SOURCES.find((s) => s === raw.source);
  const recommendation = str(raw.recommendation, 20_000).trim();

  if (!source) return { ok: false, error: `source must be one of ${SOURCES.join(", ")}, got ${JSON.stringify(raw.source)}` };

  if (!recommendation) return { ok: false, error: "recommendation is the reviewer's full text and is required" };
  const file = str(raw.file, 400);
  const line = positive(numberField(raw, "line")) ?? 0;
  const severity = FINDING_SEVERITIES.find((s) => s === raw.severity) ?? "unrated";
  const reviewer = str(raw.reviewer, 80) || source;
  const f: StoredFinding = { kind: "finding", id: str(raw.id, 80) || botId(source, reviewer, file, line, recommendation), at: now, ws, source, reviewer, file, line, severity, category: str(raw.category, 60), summary: oneLine(str(raw.summary, 300)) || summaryOf(recommendation), recommendation };

  const pr = positive(numberField(raw, "pr"));
  const repo = stringField(raw, "repo");
  const thread = stringField(raw, "thread");
  const dedupeKey = stringField(raw, "dedupeKey");

  if (pr !== undefined) f.pr = pr;

  if (repo) f.repo = repo;

  if (thread) f.thread = thread;

  if (dedupeKey) f.dedupeKey = dedupeKey.slice(0, 80);

  return { ok: true, value: f };
}

// bots

/** Which source a PR commenter is: Copilot, CodeRabbit, or another bot. */
export function sourceOfLogin(login: string): Source {
  const l = login.toLowerCase();

  if (l.includes("coderabbit")) return "coderabbit";

  if (l.includes("copilot")) return "copilot";

  return "other-bot";
}

/** A bot finding's id: the same comment gives the same id, so re-reading a PR never double counts. */
const botId = (source: string, reviewer: string, file: string, line: number, text: string): string => `b-${findingId(`${source}:${reviewer}`, "bot", file, line)}${findingId("t", "x", text.slice(0, 240), 0).slice(0, 4)}`;

const BADGE = /^(potential issue|refactor suggestion|nitpick|trivial|critical|major|minor|verification|⚠️)/i;

/** The first line of a bot comment that says something: no HTML comments, no badge line such as `_⚠️ Potential issue_ | _🟠 Major_`. */
export function summaryOf(body: string): string {
  const clean = body.replace(/<!--[\s\S]*?-->/g, "");

  for (const raw of clean.split("\n")) {
    const line = raw.replace(/\*\*|__/g, "").trim();
    const bare = line.replace(/^[_*\s|]+/, "").replace(/^[^\w\s]+\s*/u, "");

    if (!line || (BADGE.test(bare) && line.length < 80) || /^(```|<details|<summary|<\/)/.test(line)) continue;

    return oneLine(line.replace(/^[_*\s]+|[_*\s]+$/g, "")).slice(0, 200);
  }

  return oneLine(clean).slice(0, 200);
}

/** The severity a CodeRabbit badge states (`🟠 Major`); a bot that states none, Copilot included, is unrated. */
export function severityOfBot(source: Source, body: string): FindingSeverity {
  if (source !== "coderabbit") return "unrated";
  const head = body.replace(/<!--[\s\S]*?-->/g, "").slice(0, 300);

  if (/critical|🔴|🟠|\bmajor\b|potential issue/i.test(head)) return "change-requested";

  if (/\bminor\b|🟡|nitpick|🧹|\btrivial\b|🔵/i.test(head)) return "nit";

  return "unrated";
}

/** The tag in a CodeRabbit badge (`potential issue`, `refactor suggestion`, `nitpick`), else empty. */
function categoryOfBot(body: string): string {
  const m = /(potential issue|refactor suggestion|nitpick|verification)/i.exec(body.replace(/<!--[\s\S]*?-->/g, "").slice(0, 300));

  return m ? m[1]!.toLowerCase() : "";
}

/** The parts of a PR context thread this reads (`ContextThread`). */
export interface ThreadLike {
  id: string;
  path: string;
  line?: number;
  bot: boolean;
  comments: { author: string; bot: boolean; body: string }[];
}

/** The findings in a PR's bot-opened review threads: one per thread, from its first comment. A human's thread is no finding of a bot. */
export function threadFindings(threads: readonly ThreadLike[], meta: { ws: string; repo?: string; pr?: number }, now: number): StoredFinding[] {
  return threads.flatMap((t): StoredFinding[] => {
    const first = t.comments[0];

    if (!t.bot || !first || !first.body.trim()) return [];
    const source = sourceOfLogin(first.author);
    const line = t.line ?? 0;

    const f: StoredFinding = {
      kind: "finding",
      id: botId(source, first.author, t.path, line, first.body),
      at: now,
      ws: meta.ws,
      source,
      reviewer: first.author,
      thread: t.id,
      file: t.path,
      line,
      severity: severityOfBot(source, first.body),
      category: categoryOfBot(first.body),
      summary: summaryOf(first.body),
      recommendation: first.body.trim(),
    };

    if (meta.repo) f.repo = meta.repo;

    if (meta.pr !== undefined) f.pr = meta.pr;

    return [f];
  });
}

// overlap

const STOP = new Set(["the", "and", "that", "this", "with", "for", "are", "not", "but", "can", "will", "should", "could", "would", "from", "have", "has", "was", "its", "when", "which", "also", "into", "than", "then", "use", "using", "used", "code", "here", "there", "may", "might", "line", "file", "add", "consider"]);

/** The significant words of a finding's summary and the start of its recommendation. */
function tokens(f: Pick<StoredFinding, "summary" | "recommendation">): Set<string> {
  const text = `${f.summary} ${f.recommendation.slice(0, 400)}`.toLowerCase().replace(/<!--[\s\S]*?-->/g, " ");

  return new Set(text.split(/[^a-z0-9_]+/).filter((w) => w.length >= 3 && !STOP.has(w)).map((w) => (w.length > 4 && w.endsWith("s") ? w.slice(0, -1) : w)));
}

/** Jaccard similarity of two token sets, 0 to 1. */
function similarity(a: ReadonlySet<string>, b: ReadonlySet<string>): number {
  if (a.size === 0 || b.size === 0) return 0;
  let both = 0;

  for (const w of a) if (b.has(w)) both += 1;

  return both / (a.size + b.size - both);
}

/** Findings this close are the same spot, a little further the same region. The shared words needed rise with the distance. */
const SPOT_LINES = 3;

const REGION_LINES = 10;

const SPOT_MIN = 0.1;

const REGION_MIN = 0.25;

const FILE_MIN = 0.4;

const NO_FILE_MIN = 0.5;

/** Whether two findings of different reviewers are one issue: same file and spot with a little shared wording, or more shared wording the further apart. */
export function sameIssue(a: StoredFinding, b: StoredFinding, ta = tokens(a), tb = tokens(b)): boolean {
  if (a.reviewer === b.reviewer || a.ws !== b.ws) return false;
  const sim = similarity(ta, tb);

  if (!a.file || !b.file) return sim >= NO_FILE_MIN;

  if (a.file !== b.file) return false;

  if (!a.line || !b.line) return sim >= FILE_MIN;
  const d = Math.abs(a.line - b.line);

  return d <= SPOT_LINES ? sim >= SPOT_MIN : d <= REGION_LINES ? sim >= REGION_MIN : sim >= FILE_MIN;
}

export interface Cluster {
  members: Resolved[];
  sources: Source[];
  reviewers: string[];
}

/** Unions the findings of one workspace (`idx` into `findings`) that say the same thing or share a dedupe key. */
function unionWorkspace(findings: readonly Resolved[], idx: readonly number[], toks: readonly ReturnType<typeof tokens>[], union: (a: number, b: number) => void) {
  for (let x = 0; x < idx.length; x++) {
    for (let y = x + 1; y < idx.length; y++) {
      const i = idx[x]!;
      const j = idx[y]!;

      if (sameIssue(findings[i]!, findings[j]!, toks[i], toks[j])) union(i, j);
    }
  }

  const keys = new Map<string, number>();

  for (const i of idx) {
    const k = findings[i]!.dedupeKey;

    if (k === undefined) continue;
    const seen = keys.get(k);

    if (seen === undefined) keys.set(k, i);
    else union(seen, i);
  }
}

/** Findings grouped by issue: matched by text and place within a workspace, by a shared `dedupeKey`, or by an agent's link. */
export function clusters(findings: readonly Resolved[], links: readonly FindingLink[] = []): Cluster[] {
  const parent = findings.map((_, i) => i);
  const find = (i: number): number => (parent[i] === i ? i : (parent[i] = find(parent[i]!)));
  const union = (a: number, b: number) => void (parent[find(a)] = find(b));
  const toks = findings.map((f) => tokens(f));
  const byWs = new Map<string, number[]>();

  for (const [i, f] of findings.entries()) byWs.set(f.ws, [...(byWs.get(f.ws) ?? []), i]);

  for (const idx of byWs.values()) unionWorkspace(findings, idx, toks, union);

  const indexOf = new Map<string, number>();

  for (const [i, f] of findings.entries()) {
    indexOf.set(`${f.ws}\0${f.id}`, i);

    if (f.thread) indexOf.set(`${f.ws}\0${f.thread}`, i);
  }

  for (const l of links) {
    const hit = l.ids.flatMap((id) => indexOf.get(`${l.ws}\0${id}`) ?? []);

    for (const h of hit.slice(1)) union(hit[0]!, h);
  }

  const groups = new Map<number, Resolved[]>();

  for (const [i, f] of findings.entries()) groups.set(find(i), [...(groups.get(find(i)) ?? []), f]);

  return [...groups.values()].map((members) => ({ members, sources: SOURCES.filter((s) => members.some((m) => m.source === s)), reviewers: [...new Set(members.map((m) => m.reviewer))].toSorted() }));
}

// stats

export interface StatsRow {
  key: string;
  findings: number;
  actioned: number;
  /** Not actioned, any reason except needs-human. */
  notActioned: number;
  /** No disposition yet, or needs-human. */
  pending: number;
  byReason: Partial<Record<Reason, number>>;
  /** Findings another source (another reviewer, for a reviewer row) also raised. */
  overlapping: number;
  unique: number;
  ignored: number;
  /** Not-actioned findings whose reason counts as noise. */
  noise: number;
  /** Actioned plus not-actioned: the findings with a decision. */
  decided: number;
  /** Actioned findings nobody else raised: what only this reviewer gave. */
  uniqueActioned: number;
}

export interface FindingsStats {
  total: number;
  /** Findings that share an issue with a finding of another source. */
  crossSource: number;
  sources: StatsRow[];
  reviewers: StatsRow[];
  categories: StatsRow[];
  /** `cells[a][b]`: findings of source `a` that source `b` also raised (the diagonal is `a`'s findings). */
  matrix: { sources: Source[]; cells: number[][] };
  /** Issues by the set of sources that raised them: `coderabbit+copilot`. */
  sets: { key: string; issues: number }[];
  reasons: { reason: Reason; n: number }[];
}

const emptyRow = (key: string): StatsRow => ({ key, findings: 0, actioned: 0, notActioned: 0, pending: 0, byReason: {}, overlapping: 0, unique: 0, ignored: 0, noise: 0, decided: 0, uniqueActioned: 0 });

/** Share as a whole percent, or undefined with nothing to divide. */
export const percent = (n: number, of: number): number | undefined => (of === 0 ? undefined : Math.round((100 * n) / of));

export const noiseRate = (r: StatsRow) => percent(r.noise, r.decided);

export const actionedRate = (r: StatsRow) => percent(r.actioned, r.decided);

export const overlapRate = (r: StatsRow) => percent(r.overlapping, r.findings);

export const uniqueRate = (r: StatsRow) => percent(r.unique, r.findings);

/** Counts one finding into its stats row; `alone` is that no other source or reviewer raised the same issue. */
function tally(row: StatsRow, d: Disposition | undefined, alone: boolean) {
  row.findings += 1;

  if (alone) row.unique += 1;
  else row.overlapping += 1;

  if (d?.outcome === "actioned") {
    row.actioned += 1;
    row.decided += 1;

    if (alone) row.uniqueActioned += 1;

    return;
  }

  if (d?.outcome !== "not-actioned" || d.reason === "needs-human") {
    row.pending += 1;

    return;
  }

  row.notActioned += 1;
  row.decided += 1;

  if (!d.reason) return;
  row.byReason[d.reason] = (row.byReason[d.reason] ?? 0) + 1;

  if (isNoiseReason(d.reason)) row.noise += 1;

  if (d.reason === "ignored") row.ignored += 1;
}

/** Every grouping of `findings` with the overlap between sources and between reviewers. */
export function findingsStats(findings: readonly Resolved[], links: readonly FindingLink[] = []): FindingsStats {
  const groups = clusters(findings, links);

  const rowsBy = (keyOf: (f: Resolved) => string, otherOf: (c: Cluster) => readonly string[]): StatsRow[] => {
    const rows = new Map<string, StatsRow>();

    for (const c of groups) {
      for (const f of c.members) {
        const key = keyOf(f);
        const row = rows.get(key) ?? emptyRow(key);
        tally(row, f.disposition, otherOf(c).length < 2);
        rows.set(key, row);
      }
    }

    return [...rows.values()].toSorted((a, b) => b.findings - a.findings || a.key.localeCompare(b.key));
  };

  const present = SOURCES.filter((s) => findings.some((f) => f.source === s));
  const cells = present.map((a) => present.map((b) => groups.reduce((n, c) => n + (c.sources.includes(a) && (a === b || c.sources.includes(b)) ? c.members.filter((m) => m.source === a).length : 0), 0)));
  const setCounts = new Map<string, number>();

  for (const c of groups) setCounts.set(c.sources.join("+"), (setCounts.get(c.sources.join("+")) ?? 0) + 1);
  const reasonCounts = new Map<Reason, number>();

  for (const f of findings) if (f.disposition?.reason) reasonCounts.set(f.disposition.reason, (reasonCounts.get(f.disposition.reason) ?? 0) + 1);

  return {
    total: findings.length,
    crossSource: groups.reduce((n, c) => n + (c.sources.length > 1 ? c.members.length : 0), 0),
    sources: rowsBy((f) => f.source, (c) => c.sources),
    reviewers: rowsBy((f) => (f.source === "panel" || f.source === "coderabbit-cli" ? f.reviewer : f.source), (c) => c.reviewers),
    categories: rowsBy((f) => `${f.source}/${f.category || "-"}`, (c) => c.sources),
    matrix: { sources: present, cells },
    sets: [...setCounts.entries()].map(([key, issues]) => ({ key, issues })).toSorted((a, b) => b.issues - a.issues || a.key.localeCompare(b.key)),
    reasons: [...reasonCounts.entries()].map(([reason, n]) => ({ reason, n })).toSorted((a, b) => b.n - a.n),
  };
}

// text

const pc = (n: number | undefined) => (n === undefined ? "—" : `${n}%`);

function table(head: string[], rows: string[][]): string[] {
  const widths = head.map((h, i) => Math.max(h.length, ...rows.map((r) => r[i]?.length ?? 0)));
  const line = (cells: string[]) => cells.map((c, i) => (i === 0 ? c.padEnd(widths[i] ?? 0) : c.padStart(widths[i] ?? 0))).join("  ");

  return [line(head), ...rows.map(line)];
}

export const topReasons = (r: StatsRow, n = 3) =>
  Object.entries(r.byReason)
    .toSorted((a, b) => b[1] - a[1])
    .slice(0, n)
    .map(([k, v]) => `${k} ${v}`)
    .join(", ");

const rowCells = (r: StatsRow) => [r.key, String(r.findings), pc(actionedRate(r)), pc(noiseRate(r)), String(r.pending), pc(overlapRate(r)), pc(uniqueRate(r)), topReasons(r)];

const ROW_HEAD = ["", "found", "actioned", "noise", "open", "overlap", "unique", "top reasons"];

/** The stats as text: per source, per reviewer, the overlap matrix, and why findings were not acted on. */
export function renderFindingsStats(s: FindingsStats, days: number): string {
  if (s.total === 0) return `No review findings recorded in the last ${days} days. Panels record theirs at review aggregate; bots' with overbridge findings ingest.`;
  const out = [`${s.total} findings in the last ${days} days; ${s.crossSource} (${pc(percent(s.crossSource, s.total))}) were raised by more than one source.`, "", "By source (actioned and noise are shares of decided findings; open = no decision yet):", ...table(ROW_HEAD, s.sources.map(rowCells))];

  out.push("", "By reviewer:", ...table(ROW_HEAD, s.reviewers.map(rowCells)));
  const { sources, cells } = s.matrix;

  if (sources.length > 1) {
    out.push("", "Overlap (row: findings of the source; column: how many of them the other source also raised):", ...table(["", ...sources], sources.map((a, i) => [a, ...sources.map((_, j) => String(cells[i]?.[j] ?? 0))])));
  }

  const shared = s.sets.filter((x) => x.key.includes("+"));

  if (shared.length) out.push("", `Issues raised by several sources: ${shared.map((x) => `${x.key} ${x.issues}`).join(", ")}.`);

  if (s.reasons.length) out.push("", `Why findings were not acted on: ${s.reasons.map((r) => `${r.reason} ${r.n}`).join(", ")}.`);

  return out.join("\n");
}
