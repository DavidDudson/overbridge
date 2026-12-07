import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type CheckRecord, type ClaudeEvent, type ClaudeRecord, fileStore, type HistoryRecord, type UsageRecord } from "../src/history";
import { buildExport, ctrfReport, EXPORT_VERSION, type KeyValue, reviewerExportLines } from "../src/stats-export";
import { ExportMode } from "../src/export-status";
import { statsExport, type StatsDeps } from "../src/stats-cmd";
import { type ItemLink, type LinkSources, providerOf, readLinks, readSnapshot, snapshotLinks, type WorkspaceLinks } from "../src/stats-links";
import type { State } from "../src/state";
import type { TopCache } from "../src/top";
import { emptyTokens } from "../src/usage";

let dir: string;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "overbridge-stats-"));
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));

const S = 1000;
const ev = (at: number, event: ClaudeEvent, extra: Partial<ClaudeRecord> = {}): ClaudeRecord => ({ kind: "claude", at, event, ...extra });
const usage: UsageRecord = { kind: "usage", at: 20 * S, ...emptyTokens(), input: 10, output: 20, cacheCreate: 100, cacheRead: 890, calls: 2, models: { "model-a": 2 }, lastContext: 1000, peakContext: 1100, sidechainCalls: 0 };

const records: HistoryRecord[] = [
  ev(0, "UserPromptSubmit", { session: "s1" }),
  ev(1 * S, "PreToolUse", { id: "a", tool: "Bash", cls: "test", label: "bun test" }),
  ev(6 * S, "PostToolUse", { id: "a", tool: "Bash", cls: "test", label: "bun test" }),
  ev(7 * S, "PreToolUse", { id: "q", tool: "AskUserQuestion" }),
  ev(17 * S, "PostToolUse", { id: "q", tool: "AskUserQuestion" }),
  ev(20 * S, "Stop", { session: "s1" }),
  usage,
  { kind: "check", at: 40 * S, repo: "app", command: "bun test", full: "bun test --token ***", group: "test", cls: "test", queuedMs: 3 * S, runMs: 9 * S, exit: 1 },
  { kind: "check", at: 50 * S, repo: "app", command: "tsc", cls: "typecheck", queuedMs: 0, runMs: S, exit: 143, killed: true },
];

const links: WorkspaceLinks = {
  v: 1,
  ws: "w1",
  observedAt: 1,
  agent: "claude",
  repos: [{ repo: "app", slug: "acme/app", branch: "feat/12-x", claimedPr: 7, prs: [{ number: 6, state: "merged", mergedAt: "2026-01-02T00:00:00Z", url: "https://x/6", layer: { n: 1, of: 2 }, stack: [6, 7] }, { number: 7, state: "open", layer: { n: 2, of: 2 } }] }],
  items: [{ id: "ENG-12", provider: "jira", title: "T" }],
};

interface SpanT {
  name: string;
  spanId: string;
  parentSpanId?: string;
  attributes: KeyValue[];
  startTimeUnixNano: string;
}

interface Trace {
  resourceSpans: { resource: { attributes: KeyValue[] }; scopeSpans: { spans: SpanT[] }[] }[];
}

interface Ctrf {
  results: { summary: object; tests: { status: string; name: string; duration: number; suite: string; extra: object }[]; extra: object };
}

// the lines go through JSON, as a reader gets them
const traces = (lines: object[]): Trace[] => lines.flatMap((l) => ("resourceSpans" in l ? [JSON.parse(JSON.stringify(l))] : []));
const reports = (lines: object[]): Ctrf[] => lines.flatMap((l) => ("reportFormat" in l ? [JSON.parse(JSON.stringify(l))] : []));

const find = (attrs: KeyValue[], key: string) => attrs.find((a) => a.key === key)?.value;
const spansOf = (t: Trace) => t.resourceSpans[0]!.scopeSpans[0]!.spans;
const resourceOf = (t: Trace) => t.resourceSpans[0]!.resource.attributes;

describe("buildExport", () => {
  const lines = buildExport({ workspaces: [{ ws: "w1", records, links }], now: 100 * S, generator: "overbridge test" });

  test("starts with a versioned manifest", () => {
    expect(lines[0]).toMatchObject({ overbridge_export_version: EXPORT_VERSION, type: "manifest", exported_at: new Date(100 * S).toISOString(), workspaces: ["w1"] });
  });

  test("one OTLP request per session: a turn span with GenAI usage, tool spans and wait spans under it", () => {
    const trace = traces(lines);

    expect(trace).toHaveLength(1);
    const spans = spansOf(trace[0]!);
    const turn = spans.find((s) => s.name === "invoke_agent")!;

    expect(find(turn.attributes, "gen_ai.usage.input_tokens")).toEqual({ intValue: "10" });
    expect(find(turn.attributes, "gen_ai.usage.output_tokens")).toEqual({ intValue: "20" });
    expect(find(turn.attributes, "gen_ai.usage.cache_creation.input_tokens")).toEqual({ intValue: "100" });
    expect(find(turn.attributes, "gen_ai.usage.cache_read.input_tokens")).toEqual({ intValue: "890" });
    expect(find(turn.attributes, "overbridge.context.peak_tokens")).toEqual({ intValue: "1100" });
    expect(find(turn.attributes, "overbridge.usage.cache_hit_rate")).toEqual({ doubleValue: 0.89 });
    expect(find(turn.attributes, "overbridge.turn.tool_calls")).toEqual({ intValue: "2" });
    // 20s turn: 5s in Bash, 10s answering a question, the rest is the model's
    expect(find(turn.attributes, "overbridge.turn.working_ms")).toEqual({ intValue: "5000" });
    expect(turn.startTimeUnixNano).toBe("0");

    const children = spans.filter((s) => s.parentSpanId);
    expect(children.map((s) => s.name).sort()).toEqual(["execute_tool", "execute_tool", "overbridge.wait"]);
    const wait = children.find((s) => s.name === "overbridge.wait")!;
    expect(find(wait.attributes, "overbridge.wait.kind")).toEqual({ stringValue: "blocked_question" });
    expect(new Set(children.map((s) => s.parentSpanId))).toEqual(new Set([turn.spanId]));
  });

  test("the resource carries the workspace, session and the PR and item links", () => {
    const resource = resourceOf(traces(lines)[0]!);

    expect(find(resource, "service.name")).toEqual({ stringValue: "overbridge" });
    expect(find(resource, "overbridge.session.id")).toEqual({ stringValue: "s1" });
    expect(find(resource, "overbridge.repo")).toEqual({ arrayValue: { values: [{ stringValue: "acme/app" }] } });
    expect(find(resource, "overbridge.pr.number")).toEqual({ arrayValue: { values: [{ intValue: "6" }, { intValue: "7" }] } });
    expect(find(resource, "overbridge.pr.merged_at")).toEqual({ arrayValue: { values: [{ stringValue: "2026-01-02T00:00:00Z" }, { stringValue: "" }] } });
    expect(find(resource, "overbridge.pr.stack_layer")).toEqual({ arrayValue: { values: [{ stringValue: "1/2" }, { stringValue: "2/2" }] } });
    expect(find(resource, "overbridge.item.id")).toEqual({ arrayValue: { values: [{ stringValue: "ENG-12" }] } });
    expect(find(resource, "overbridge.links.json")).toEqual({ stringValue: JSON.stringify(links) });
  });

  test("a CTRF report per check run, a killed run is neither passed nor failed", () => {
    const found = reports(lines);

    expect(found.map((r) => r.results.tests[0]!.status)).toEqual(["failed", "other"]);
    expect(found[0]!.results).toMatchObject({ summary: { tests: 1, failed: 1, start: 31 * S, stop: 40 * S }, extra: { workspace: "w1", repo: "app", queue_ms: 3 * S } });
    expect(found[0]!.results.tests[0]).toMatchObject({ name: "test", duration: 9 * S, suite: "app", extra: { command: "bun test", cls: "test" } });
  });

  test("the whole redacted command line is exported only on request", () => {
    const full = buildExport({ workspaces: [{ ws: "w1", records, links }], now: 100 * S, fullCommands: true });

    expect(reports(full)[0]!.results.tests[0]).toMatchObject({ extra: { command: "bun test --token ***" } });
  });

  test("ids are stable between runs, so a reader can dedupe", () => {
    const again = buildExport({ workspaces: [{ ws: "w1", records, links }], now: 200 * S });

    // the open stage span runs to the export time; a reader keys stage lines on workspace, stage and start
    const steady = (all: object[]) => all.slice(1).filter((l) => !("stage" in l));
    expect(JSON.stringify(steady(again))).toBe(JSON.stringify(steady(lines).map((l) => ("reportFormat" in l ? { ...l, timestamp: new Date(200 * S).toISOString() } : l))));
    const key = (all: object[]) => all.flatMap((l) => ("stage" in l ? [JSON.stringify(l.stage).replace(/"end".*$/, "")] : []));
    expect(key(again)).toEqual(key(lines));
  });

  test("history from before tokens, sessions or links still exports, with those attributes absent", () => {
    const old = buildExport({ workspaces: [{ ws: "w2", records: [ev(0, "UserPromptSubmit"), ev(5 * S, "Stop")] }], now: 1 });
    const trace = traces(old)[0]!;

    expect(find(spansOf(trace)[0]!.attributes, "gen_ai.usage.input_tokens")).toBeUndefined();
    expect(find(resourceOf(trace), "overbridge.session.id")).toEqual({ stringValue: "unknown" });
  });

  test("ctrfReport maps exit codes", () => {
    const r = (exit: number, killed: boolean): CheckRecord => {
      const rec: CheckRecord = { kind: "check", at: 10, repo: "a", command: "x", cls: "other", queuedMs: 0, runMs: 5, exit };

      if (killed) rec.killed = true;

      return rec;
    };

    expect(ctrfReport("w", r(0, false), 1).results.tests[0]!.status).toBe("passed");
    expect(ctrfReport("w", r(1, false), 1).results.tests[0]!.status).toBe("failed");
    expect(ctrfReport("w", r(143, true), 1).results.tests[0]!.status).toBe("other");
  });
});

describe("buildExport: call output, failure class, usage per model, interruptions and Nx", () => {
  const byModel = { "model-a": { ...emptyTokens(), input: 4, output: 5, cacheCreate: 6, cacheCreate1h: 1, cacheRead: 7, calls: 2, thinking: 3 } };

  const recs: HistoryRecord[] = [
    ev(0, "UserPromptSubmit", { session: "s1" }),
    ev(1 * S, "UserPromptSubmit", { session: "s1" }),
    ev(2 * S, "PreToolUse", { id: "a", tool: "Bash", cls: "test", label: "bun test" }),
    ev(3 * S, "PostToolUse", { id: "a", tool: "Bash", out: 120, err: 4, lines: 9 }),
    ev(4 * S, "PreToolUse", { id: "b", tool: "Bash", cls: "other", label: "ls" }),
    ev(5 * S, "PostToolUseFailure", { id: "b", tool: "Bash", out: 37, fail: "exit 2: bad flag" }),
    ev(6 * S, "Stop", { session: "s1" }),
    { ...usage, at: 6 * S, byModel },
    ev(10 * S, "UserPromptSubmit", { session: "s1" }),
    ev(11 * S, "Stop", { session: "s1" }),
    { kind: "check", at: 40 * S, repo: "app", command: "nx", cls: "test", queuedMs: 0, runMs: S, exit: 0, nx: { hit: 3, miss: 1, replay: 2, startupMs: 800, daemon: false } },
    { kind: "check", at: 50 * S, repo: "app", command: "tsc", cls: "typecheck", queuedMs: 0, runMs: S, exit: 0 },
  ];

  const out = buildExport({ workspaces: [{ ws: "w3", records: recs }], now: 100 * S });
  const spans = spansOf(traces(out)[0]!);
  const turns = spans.filter((s) => s.name === "invoke_agent");
  const tools = spans.filter((s) => s.name === "execute_tool");

  test("a tool span carries its output size, or its failure class, never the command", () => {
    const [ok, failed] = tools;

    expect(find(ok!.attributes, "overbridge.tool.out_chars")).toEqual({ intValue: "120" });
    expect(find(ok!.attributes, "overbridge.tool.err_chars")).toEqual({ intValue: "4" });
    expect(find(ok!.attributes, "overbridge.tool.out_lines")).toEqual({ intValue: "9" });
    expect(find(ok!.attributes, "overbridge.tool.fail")).toBeUndefined();
    expect(find(failed!.attributes, "overbridge.tool.fail")).toEqual({ stringValue: "exit 2: bad flag" });
    expect(find(failed!.attributes, "overbridge.tool.out_chars")).toBeUndefined();
  });

  test("a turn carries its tokens per model as JSON, absent without byModel", () => {
    const json = find(turns[0]!.attributes, "overbridge.usage.by_model");

    expect(json && "stringValue" in json ? JSON.parse(json.stringValue) : undefined).toEqual({ "model-a": { input: 4, output: 5, cacheCreate: 6, cacheCreate1h: 1, cacheRead: 7, calls: 2 } });
    expect(find(turns[1]!.attributes, "overbridge.usage.by_model")).toBeUndefined();

    const plain = buildExport({ workspaces: [{ ws: "w1", records, links }], now: 100 * S });
    expect(find(spansOf(traces(plain)[0]!).find((s) => s.name === "invoke_agent")!.attributes, "overbridge.usage.by_model")).toBeUndefined();
  });

  test("a turn whose prompt arrived before the previous turn stopped is marked", () => {
    expect(turns.map((t) => find(t.attributes, "overbridge.turn.interrupted_before"))).toEqual([{ boolValue: true }, { boolValue: false }]);
  });

  test("CTRF extra carries the Nx cache counts, absent on a run with none", () => {
    const [nx, plain] = reports(out).map((r) => r.results.tests[0]!.extra);

    expect(nx).toMatchObject({ nx_hit: 3, nx_miss: 1, nx_replay: 2, nx_startup_ms: 800, nx_daemon: false });
    expect(Object.keys(plain!).filter((k) => k.startsWith("nx_"))).toEqual([]);
  });
});

describe("links", () => {
  const state: State = { version: 1, workspaces: { w1: { created: "2026-01-01T00:00:00Z", repos: { app: { branch: "feat/12-x", pr: 7, reboundFrom: { branch: "task/a", pr: 6 } } } } } };

  const cache: TopCache = {
    at: 0,
    links: [
      { label: "PR #7", url: "https://x/7", status: "pending", pr: { repo: "app", number: 7, title: "t", draft: false, dir: "/d", stack: [6, 7], layer: { n: 2, of: 2 } } },
      { label: "ENG-12", url: "https://j/ENG-12", item: { id: "ENG-12", title: "Do it", status: "In Progress" } },
    ],
  };

  const sources = (extra: Partial<LinkSources> = {}): LinkSources => ({ state: () => state, topCache: () => cache, slug: () => "acme/app", run: undefined, previous: () => undefined, ...extra });

  test("reads claims, PR urls and stack layers from the top cache and the items it links", () => {
    const l = readLinks("w1", sources(), 5);

    expect(l).toMatchObject({ v: 1, ws: "w1", agent: "claude", created: "2026-01-01T00:00:00Z", observedAt: 5 });
    expect(l.repos[0]).toMatchObject({ repo: "app", slug: "acme/app", branch: "feat/12-x", claimedPr: 7, reboundFrom: { branch: "task/a", pr: 6 } });
    expect(l.repos[0]!.prs).toEqual([{ number: 7, url: "https://x/7", state: "open", layer: { n: 2, of: 2 }, stack: [6, 7] }]);
    expect(l.items).toEqual([{ id: "ENG-12", provider: "jira", title: "Do it", url: "https://j/ENG-12" }]);
  });

  test("asks gh for the merge time, and a failed lookup keeps what was known", () => {
    const asked: string[][] = [];
    const ok = readLinks("w1", sources({ run: (cmd) => (asked.push(cmd), { ok: true, stdout: '{"mergedAt":"2026-02-03T00:00:00Z","state":"MERGED","url":"https://x/7","createdAt":"2026-02-01T00:00:00Z","isDraft":false}', stderr: "", code: 0 }) }));

    expect(asked[0]).toEqual(["gh", "pr", "view", "7", "-R", "acme/app", "--json", "mergedAt,createdAt,url,state,isDraft,author,reviews,commits,statusCheckRollup"]);
    expect(asked[1]?.slice(0, 3)).toEqual(["gh", "api", "repos/acme/app/issues/7/events"]);
    expect(ok.repos[0]!.prs[0]).toMatchObject({ number: 7, state: "merged", mergedAt: "2026-02-03T00:00:00Z" });
    const bad = readLinks("w1", sources({ run: () => ({ ok: false, stdout: "", stderr: "x", code: 1 }) }));
    expect(bad.repos[0]!.prs[0]).toMatchObject({ number: 7, state: "open" });
  });

  test("a snapshot outlives the workspace: PRs it left and merge times are kept", () => {
    const first = snapshotLinks("w1", sources({ run: () => ({ ok: true, stdout: '{"mergedAt":"2026-02-03T00:00:00Z","state":"MERGED"}', stderr: "", code: 0 }) }), dir, 1);
    expect(readSnapshot("w1", dir)).toEqual(first);
    const gone = readLinks("w1", sources({ state: () => ({ version: 1, workspaces: {} }), topCache: () => ({ at: 0, links: [] }), previous: () => readSnapshot("w1", dir) }), 9);

    expect(gone.repos[0]!.prs[0]).toMatchObject({ number: 7, mergedAt: "2026-02-03T00:00:00Z" });
    expect(gone.items.map((i) => i.id)).toEqual(["ENG-12"]);
  });

  test.each<[string, ItemLink["provider"]]>([["ENG-12", "jira"], ["acme/app#12", "github"], ["#12", "github"], ["???", "unknown"]])("%s is a %s item", (id, provider) => expect(providerOf(id)).toBe(provider));
});

describe("statsExport", () => {
  const deps = (written: { path?: string | undefined; text: string }[]): StatsDeps => {
    const store = fileStore(join(dir, "h"));

    for (const r of records) store.append("w1", r);
    store.append("w2", ev(0, "UserPromptSubmit"));

    return { store, links: (ws, offline) => (ws === "w1" && !offline ? links : undefined), now: () => 100 * S, emit: (path, text) => void written.push({ path, text }), generator: "overbridge test" };
  };

  test("writes every workspace's lines as JSONL to the default path, or one workspace to stdout", () => {
    const out: { path?: string | undefined; text: string }[] = [];
    const r = statsExport([], deps(out), join(dir, "o.jsonl"));

    expect(r.path).toBe(join(dir, "o.jsonl"));
    expect(out[0]!.text.endsWith("\n")).toBe(true);
    const parsed = out[0]!.text.trim().split("\n").map((l) => JSON.parse(l));
    expect(parsed[0].workspaces).toEqual(["w1", "w2"]);
    expect(parsed).toHaveLength(r.lines);

    statsExport(["--ws", "w1", "--out", "-"], deps(out));
    expect(out[1]!.path).toBeUndefined();
    expect(out[1]!.text).toContain("overbridge.pr.number");
    statsExport(["--ws", "w1", "--out", "-", "--offline"], deps(out));
    expect(out[2]!.text).not.toContain("overbridge.pr.number");
  });

  const liveCases: readonly [string[], boolean, ExportMode][] = [
    [[], true, ExportMode.Online],
    [["--offline"], true, ExportMode.Offline],
    [["--ws", "w1"], false, ExportMode.Online],
    [["--hours", "1"], false, ExportMode.Online],
    [["--out", "-"], false, ExportMode.Online],
  ];

  for (const [args, live, mode] of liveCases) {
    test(`${JSON.stringify(args)} is live ${live} in mode ${mode}`, () => {
      const out: { path?: string | undefined; text: string }[] = [];
      const r = statsExport(args, deps(out), join(dir, "o.jsonl"));

      expect([r.live, r.mode]).toEqual([live, mode]);
    });
  }

  test("--hours leaves out older records, and bad flags are refused", () => {
    const out: { path?: string | undefined; text: string }[] = [];
    statsExport(["--hours", "0.01", "--out", "-"], deps(out));
    const parsed = out[0]!.text.trim().split("\n").map((l) => JSON.parse(l));

    expect(parsed[0].since).toBeDefined();
    expect(() => statsExport(["--hours=-1"], deps(out))).toThrow(/usage/);
    expect(() => statsExport(["--ws", "nope"], deps(out))).toThrow(/no history/);
    expect(() => statsExport(["extra"], deps(out))).toThrow(/usage/);
  });
});

describe("reviewer export lines", () => {
  test("one line per reviewer over the window, with absent values left out", () => {
    const record = { kind: "review" as const, at: 5000, repo: "app", tree: "t", own: true, skipped: [], reviewers: [{ name: "sec", inScope: true, found: { changeRequested: 1, nit: 0, future: 0 }, kept: { changeRequested: 1, nit: 0, future: 0 }, status: "ok" as const, ms: 60_000 }, { name: "ui", inScope: true, found: { changeRequested: 0, nit: 0, future: 0 }, kept: { changeRequested: 0, nit: 0, future: 0 } }] };
    const lines = reviewerExportLines([{ ws: "w", records: [record] }], 0);
    expect(lines.map((l) => l.reviewer.name)).toEqual(["sec", "ui"]);
    expect(lines[0]?.reviewer).toMatchObject({ runs: 1, found: 1, median_ms: 60_000, p95_ms: 60_000, useful_per_minute: 1 });
    expect(lines[1]?.reviewer.median_ms).toBeUndefined();
    expect(lines[1]?.reviewer.cost_usd).toBeUndefined();
    expect(reviewerExportLines([{ ws: "w", records: [record] }], 9999)).toEqual([]);
  });
});
