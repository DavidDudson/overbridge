import { createHash } from "node:crypto";
import { type CheckRecord, checkFailed, foldHistory, type HistoryRecord, type ToolSpan, type TurnRow, type WaitSpan, WaitKind } from "./history";
import type { WorkspaceLinks } from "./stats-links";
import { cacheHitRate, contextOf } from "./usage";

/**
 * `overbridge stats export`: the performance history as JSON lines for analysis. The format is documented in
 * docs/stats-export.md and versioned by `EXPORT_VERSION`; changes inside a version only add fields, attributes and
 * line types, so a reader that ignores what it does not know keeps working.
 *
 * Three line types, told apart by their top-level key:
 * - the manifest (`overbridge_export_version`), first;
 * - an OTLP/JSON `ExportTraceServiceRequest` (`resourceSpans`) per workspace session: a span per turn
 *   (OpenTelemetry GenAI `invoke_agent`), per tool call (`execute_tool`) and per wait on the user;
 * - a CTRF report (`reportFormat`) per `overbridge check` run.
 */

export const EXPORT_VERSION = 1;

/** Name of the instrumentation scope on every span. */
export const SCOPE_NAME = "overbridge.stats";

/** An OTLP/JSON `AnyValue`. */
type Any = { stringValue: string } | { intValue: string } | { doubleValue: number } | { boolValue: boolean } | { arrayValue: { values: Any[] } };

export interface KeyValue {
  key: string;
  value: Any;
}

/** Typed attribute constructors. Each gives no attribute for an undefined value, so an absent fact is absent, not 0 or "". */
const one = (key: string, value: Any | undefined): KeyValue[] => (value === undefined ? [] : [{ key, value }]);
const str = (key: string, v: string | undefined) => one(key, v === undefined ? undefined : { stringValue: v });
const int = (key: string, v: number | undefined) => one(key, v === undefined ? undefined : { intValue: String(Math.round(v)) });
const dbl = (key: string, v: number | undefined) => one(key, v === undefined ? undefined : { doubleValue: v });
const strs = (key: string, v: readonly string[]) => one(key, { arrayValue: { values: v.map((stringValue) => ({ stringValue })) } });
const ints = (key: string, v: readonly number[]) => one(key, { arrayValue: { values: v.map((n) => ({ intValue: String(n) })) } });
const flags = (key: string, v: readonly boolean[]) => one(key, { arrayValue: { values: v.map((boolValue) => ({ boolValue })) } });

/** The attributes, in the order given. */
export const attrs = (...parts: KeyValue[][]): KeyValue[] => parts.flat();

const nano = (ms: number) => String(BigInt(Math.round(ms)) * 1_000_000n);

const hex = (text: string, len: number) => createHash("sha256").update(text).digest("hex").slice(0, len);

export interface Span {
  traceId: string;
  spanId: string;
  parentSpanId?: string;
  name: string;
  /** 1: internal. */
  kind: 1;
  startTimeUnixNano: string;
  endTimeUnixNano: string;
  attributes: KeyValue[];
  /** 2: error. */
  status?: { code: 2 };
}

const OTEL_WAIT_KIND: Record<WaitKind, string> = {
  [WaitKind.Permission]: "blocked_permission",
  [WaitKind.Question]: "blocked_question",
  [WaitKind.Idle]: "idle",
  [WaitKind.Away]: "away",
};

const topModel = (models: Record<string, number>) => Object.entries(models).sort(([a, x], [b, y]) => y - x || a.localeCompare(b))[0]?.[0];

/** The attributes that tie a workspace to its repos, branches, PRs and work items. Arrays line up: entry n of each `overbridge.pr.*` is the same PR. */
export function linkAttributes(links: WorkspaceLinks | undefined): KeyValue[] {
  if (!links) return [];
  const prs = links.repos.flatMap((r) => r.prs.map((p) => ({ r, p })));

  return attrs(
    strs("overbridge.repo", links.repos.map((r) => r.slug ?? r.repo)),
    strs("overbridge.repo.name", links.repos.map((r) => r.repo)),
    strs("overbridge.branch", links.repos.flatMap((r) => (r.branch ? [r.branch] : []))),
    ints("overbridge.pr.number", prs.map(({ p }) => p.number)),
    strs("overbridge.pr.repo", prs.map(({ r }) => r.slug ?? r.repo)),
    strs("overbridge.pr.url", prs.map(({ p }) => p.url ?? "")),
    strs("overbridge.pr.state", prs.map(({ p }) => p.state ?? "unknown")),
    strs("overbridge.pr.merged_at", prs.map(({ p }) => p.mergedAt ?? "")),
    strs("overbridge.pr.stack_layer", prs.map(({ p }) => (p.layer ? `${p.layer.n}/${p.layer.of}` : ""))),
    flags("overbridge.pr.claimed", prs.map(({ r, p }) => r.claimedPr === p.number)),
    strs("overbridge.item.id", links.items.map((i) => i.id)),
    strs("overbridge.item.provider", links.items.map((i) => i.provider)),
    strs("overbridge.item.title", links.items.map((i) => i.title ?? "")),
    str("overbridge.links.json", JSON.stringify(links)),
  );
}

function turnSpan(trace: string, ws: string, session: string, t: TurnRow): Span[] {
  const id = (what: string, at: number, n = 0) => hex(`${trace}|${what}|${at}|${n}`, 16);
  const turnId = id("turn", t.start);
  const u = t.usage;

  const turn: Span = {
    traceId: trace,
    spanId: turnId,
    name: "invoke_agent",
    kind: 1,
    startTimeUnixNano: nano(t.start),
    endTimeUnixNano: nano(t.end),
    attributes: attrs(
      str("gen_ai.operation.name", "invoke_agent"),
      str("gen_ai.provider.name", "anthropic"),
      str("gen_ai.request.model", u ? topModel(u.models) : undefined),
      int("gen_ai.usage.input_tokens", u?.input),
      int("gen_ai.usage.output_tokens", u?.output),
      int("gen_ai.usage.cache_creation.input_tokens", u?.cacheCreate),
      int("gen_ai.usage.cache_read.input_tokens", u?.cacheRead),
      int("overbridge.usage.input_total_tokens", u ? contextOf(u) : undefined),
      int("overbridge.usage.cache_creation_1h_tokens", u?.cacheCreate1h),
      int("overbridge.usage.thinking_tokens", u?.thinking),
      int("overbridge.usage.calls", u?.calls),
      int("overbridge.usage.sidechain_calls", u?.sidechainCalls),
      int("overbridge.usage.web_search_requests", u?.webSearch),
      int("overbridge.usage.web_fetch_requests", u?.webFetch),
      dbl("overbridge.usage.cache_hit_rate", u ? cacheHitRate(u) : undefined),
      u ? strs("overbridge.usage.models", Object.entries(u.models).map(([m, n]) => `${m}=${n}`)) : [],
      int("overbridge.context.tokens", u?.lastContext),
      int("overbridge.context.peak_tokens", u?.peakContext),
      str("overbridge.workspace", ws),
      str("overbridge.session.id", session),
      int("overbridge.turn.index", t.index),
      int("overbridge.turn.tool_calls", t.calls.length),
      int("overbridge.turn.tool_failures", t.calls.filter((c) => c.failed).length),
      int("overbridge.turn.gap_before_ms", t.before ? t.before.end - t.before.start : undefined),
      int("overbridge.turn.working_ms", t.workingMs),
      int("overbridge.turn.tool_ms", t.toolMs),
      int("overbridge.turn.blocked_ms", t.permissionMs + t.questionMs),
      int("overbridge.turn.permission_ms", t.permissionMs),
      int("overbridge.turn.question_ms", t.questionMs),
    ),
  };

  const call = (c: ToolSpan, n: number): Span => {
    const span: Span = {
      traceId: trace,
      spanId: id("tool", c.start, n),
      parentSpanId: turnId,
      name: "execute_tool",
      kind: 1,
      startTimeUnixNano: nano(c.start),
      endTimeUnixNano: nano(c.end),
      attributes: attrs(str("gen_ai.operation.name", "execute_tool"), str("gen_ai.tool.name", c.tool), str("overbridge.tool.cls", c.cls), str("overbridge.tool.label", c.label)),
    };

    if (c.failed) span.status = { code: 2 };

    return span;
  };

  const wait = (w: WaitSpan, n: number, parent?: string): Span => {
    const span: Span = {
      traceId: trace,
      spanId: id("wait", w.start, n),
      name: "overbridge.wait",
      kind: 1,
      startTimeUnixNano: nano(w.start),
      endTimeUnixNano: nano(w.end),
      attributes: attrs(str("overbridge.wait.kind", OTEL_WAIT_KIND[w.kind]), str("overbridge.wait.tool", w.tool), str("overbridge.workspace", ws), str("overbridge.session.id", session)),
    };

    if (parent) span.parentSpanId = parent;

    return span;
  };

  return [...(t.before ? [wait(t.before, 0)] : []), turn, ...t.calls.map(call), ...t.waits.map((w, n) => wait(w, n + 1, turnId))];
}

/** The OTLP request lines for one workspace: a trace per session. */
export function traceLines(ws: string, records: readonly HistoryRecord[], links: WorkspaceLinks | undefined, awayAfterMs?: number): object[] {
  const { turns } = foldHistory(records, awayAfterMs);
  const sessions = new Map<string, TurnRow[]>();

  for (const t of turns) sessions.set(t.session ?? "unknown", [...(sessions.get(t.session ?? "unknown") ?? []), t]);

  return [...sessions].map(([session, rows]) => {
    const trace = hex(`${ws}|${session}`, 32);

    return {
      resourceSpans: [
        {
          resource: { attributes: attrs(str("service.name", "overbridge"), str("overbridge.workspace", ws), str("overbridge.session.id", session), str("overbridge.agent", links?.agent ?? "claude"), linkAttributes(links)) },
          scopeSpans: [{ scope: { name: SCOPE_NAME, version: String(EXPORT_VERSION) }, spans: rows.flatMap((t) => turnSpan(trace, ws, session, t)) }],
        },
      ],
    };
  });
}

/** CTRF's status for a check run: a killed run is neither a pass nor a failure of the command. */
export const ctrfStatus = (r: Pick<CheckRecord, "exit" | "killed">): "passed" | "failed" | "other" => (r.killed ? "other" : checkFailed(r) ? "failed" : "passed");

/** A CTRF report for one `overbridge check` run. `start` and `stop` are epoch ms, as CTRF has them. */
export function ctrfReport(ws: string, r: CheckRecord, now: number, fullCommand = false) {
  const status = ctrfStatus(r);
  const start = r.at - r.runMs;

  return {
    reportFormat: "CTRF",
    specVersion: "0.0.0",
    reportId: hex(`${ws}|check|${r.at}|${r.repo}|${r.command}`, 32).replace(/^(.{8})(.{4})(.{4})(.{4})(.{12}).*$/, "$1-$2-$3-$4-$5"),
    timestamp: new Date(now).toISOString(),
    generatedBy: "overbridge",
    results: {
      tool: { name: "overbridge check" },
      summary: { tests: 1, passed: status === "passed" ? 1 : 0, failed: status === "failed" ? 1 : 0, pending: 0, skipped: 0, other: status === "other" ? 1 : 0, start, stop: r.at },
      tests: [
        {
          name: r.group ?? r.command,
          status,
          duration: r.runMs,
          suite: r.repo,
          extra: { cls: r.cls, command: fullCommand ? (r.full ?? r.command) : r.command, exit: r.exit, queue_ms: r.queuedMs, killed: r.killed === true },
        },
      ],
      extra: { workspace: ws, repo: r.repo, queue_ms: r.queuedMs },
    },
  };
}

export interface Manifest {
  overbridge_export_version: number;
  type: "manifest";
  exported_at: string;
  since?: string;
  generator?: string;
  workspaces: string[];
}

export interface ExportInput {
  /** Each workspace's records inside the window, and its links. */
  workspaces: readonly { ws: string; records: readonly HistoryRecord[]; links?: WorkspaceLinks | undefined }[];
  now: number;
  /** Start of the window, epoch ms; undefined for all history. */
  since?: number | undefined;
  generator?: string;
  /** Put each check's whole (redacted) command line in the report, not the short label. */
  fullCommands?: boolean | undefined;
}

/** Every line of an export, manifest first. Pure. */
export function buildExport(input: ExportInput): object[] {
  const { workspaces, now } = input;

  const manifest: Manifest = { overbridge_export_version: EXPORT_VERSION, type: "manifest", exported_at: new Date(now).toISOString(), workspaces: workspaces.map((w) => w.ws) };

  if (input.since !== undefined) manifest.since = new Date(input.since).toISOString();

  if (input.generator) manifest.generator = input.generator;

  const lines = workspaces.flatMap((w) => [
    ...traceLines(w.ws, w.records, w.links),
    ...w.records.flatMap((r) => (r.kind === "check" ? [ctrfReport(w.ws, r, now, input.fullCommands)] : [])),
  ]);

  return [manifest, ...lines];
}
