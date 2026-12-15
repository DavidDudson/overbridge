// Seeded history records for the perf views' golden (tools/perf-golden.ts) and benchmark (tools/bench-perf-views.ts).
import type { HistoryRecord } from "../src/history";
import type { JsonObject } from "../src/json";
import type { PriceTable } from "../src/prices";

export const NOW = 1_760_000_000_000;
export const MIN = 60_000;
export const HOUR = 3_600_000;
export const DAY = 24 * HOUR;

let seed = 7;

export const reseed = (s: number) => {
  seed = s;
};

const rnd = () => {
  seed = (seed * 1664525 + 1013904223) % 4294967296;

  return seed / 4294967296;
};

const int = (lo: number, hi: number) => lo + Math.floor(rnd() * (hi - lo + 1));
const pick = <T>(xs: readonly T[]): T => xs[Math.floor(rnd() * xs.length)]!;

export const PRICES: PriceTable = {
  "claude-sonnet-5-5": { input: 3, output: 15, cacheWrite5m: 3.75, cacheWrite1h: 6, cacheRead: 0.3 },
  "claude-opus-5-5": { input: 15, output: 75, cacheRead: 1.5 },
};

const MODELS = ["claude-sonnet-5-5", "claude-opus-5-5", "claude-haiku-5-5"];

const BASH = [
  { command: "bun test test/a.test.ts", cls: "test", label: "bun test", pattern: "bun test <path>" },
  { command: "git status", cls: "git", label: "git status", pattern: "git status" },
  { command: "rg foo src", cls: "other", label: "rg", pattern: "rg <word> <path>" },
  { command: "just lint", cls: "lint", label: "just lint", pattern: "just lint" },
  { command: "cargo build -p x", cls: "build", label: "cargo build", pattern: "cargo build -p <word>" },
] as const;

const TOOLS = ["Read", "Edit", "Grep", "Skill", "REPL", "WebFetch"];
const SKILLS = ["loop-item", "ship-pr"];

const CHECKS = [
  { command: "just check", group: "check", cls: "test" },
  { command: "bun test", group: "test", cls: "test" },
  { command: "cargo clippy", group: "cargo clippy", cls: "lint" },
] as const;

type Rec = JsonObject;

function usageOf(calls: number, withCompaction: boolean) {
  const model = pick(MODELS);
  const t = () => ({ input: int(10, 900), output: int(50, 4000), cacheCreate: int(0, 20000), cacheCreate1h: int(0, 5000), cacheRead: int(1000, 90000), thinking: int(0, 800), calls, webSearch: int(0, 1), webFetch: int(0, 2) });
  const total = t();
  const out = { ...total, models: { [model]: calls }, lastContext: int(20000, 150000), peakContext: int(100000, 190000), sidechainCalls: int(0, 2), byModel: { [model]: { ...total } }, ...(withCompaction && { compactions: [{ trigger: pick(["auto", "manual"]), before: 170000, after: 24000 }, { trigger: "auto", before: 160000 }] }) };

  return out;
}

export function workspace(ws: string, startAt: number, turns: number, seedPr: boolean): Rec[] {
  const r: Rec[] = [];
  let t = startAt;
  let n = 0;
  const push = (rec: Rec) => r.push({ at: t, ...rec });
  push({ kind: "stage", stage: "plan", cell: "active" });
  push({ kind: "claude", event: "SessionStart", session: ws + "-s1", source: "startup" });

  for (let i = 0; i < turns; i++) {
    t += int(1, 90) * MIN * (rnd() < 0.08 ? 40 : 1);
    const auto = rnd() < 0.15;
    push({ kind: "claude", event: "UserPromptSubmit", session: ws + "-s1", chars: int(5, 3000), ...(auto && { auto: true }) });
    const calls: string[] = [];

    for (let c = 0; c < int(0, 7); c++) {
      t += int(100, 4000);
      const id = ws + "-" + ++n;
      const bash = rnd() < 0.4 ? pick(BASH) : undefined;
      const tool = bash ? "Bash" : rnd() < 0.05 ? "AskUserQuestion" : pick(TOOLS);
      const label = tool === "Skill" ? pick(SKILLS) : bash?.label;
      push({ kind: "claude", event: "PreToolUse", tool, id, ...(bash && { cls: bash.cls, label, pattern: bash.pattern, segs: int(1, 3), pipes: int(0, 1) }), ...(tool === "Skill" && { label }), ...(rnd() < 0.1 && tool === "REPL" && { script: { interp: "node", bytes: int(10, 900), imports: ["fs"], reads: 1, writes: 0, json: true } }) });

      if (rnd() < 0.12) {
        t += int(500, 30000);
        push({ kind: "claude", event: "Notification", ntype: "permission_prompt" });
      }

      t += int(50, tool === "AskUserQuestion" ? 90000 : 60000);
      const failed = rnd() < 0.1;
      push({ kind: "claude", event: failed ? "PostToolUseFailure" : "PostToolUse", tool, id, ...(failed ? { fail: pick(["exit", "denied", "timeout"]), out: int(0, 90) } : { out: int(0, 20000), err: int(0, 300), lines: int(0, 400) }) });
      calls.push(id);

      if (failed && rnd() < 0.4) {
        const source = pick(["guard", "classifier", "permission", "user"] as const);
        push({ kind: "denial", source, tool, rule: source + ":" + pick(["no-main", "rm", "net"]), reason: "refused " + pick(["a path", "a command"]), ...(bash && { cls: bash.cls }) });
      }
    }

    if (rnd() < 0.06) {
      push({ kind: "claude", event: "PreCompact", trigger: "auto" });
      push({ kind: "claude", event: "PostCompact" });
    }

    if (rnd() < 0.2) {
      const agent = "a" + int(1, 1e6);
      push({ kind: "claude", event: "SubagentStart", agent, atype: pick(["Explore", "general-purpose"]) });
      t += int(1000, 120000);
      push({ kind: "claude", event: "SubagentStop", agent, atype: "Explore" });
      push({ kind: "subagent", agent, atype: "Explore", usage: usageOf(int(1, 5), false) });
    }

    t += int(500, 5000);
    push({ kind: "claude", event: "Stop", session: ws + "-s1" });
    push({ kind: "usage", ...usageOf(int(1, 9), rnd() < 0.1) });
    push({ kind: "context", start: int(1000, 9000), end: int(10000, 90000), added: int(-5000, 9000), calls: calls.map((id) => ({ id, tool: "Read", before: 1000, after: 2000, added: int(10, 5000) })), loads: [{ kind: "rule", src: "~/a/CLAUDE.md", tokens: int(10, 900), call: calls[0] }] });

    if (rnd() < 0.3) {
      const g = pick(CHECKS);
      t += int(1000, 20000);
      const exit = rnd() < 0.25 ? 1 : 0;
      push({ kind: "check", repo: pick(["overbridge", "app"]), command: g.command, full: g.command + " --quiet", group: g.group, cls: g.cls, queuedMs: int(0, 90000), ...(rnd() < 0.5 && { waitsMs: { cap: int(0, 3000), gate: int(0, 5000) } }), ...(rnd() < 0.2 && { heavy: true }), runMs: int(1000, 600000), exit, ...(exit && rnd() < 0.3 && { killed: true }), ...(rnd() < 0.3 && { limitS: 600 }), ...(rnd() < 0.3 && { nx: { hit: int(0, 9), miss: int(0, 5), replay: int(0, 2), startupMs: int(100, 3000), daemon: true } }) });
    }

    if (rnd() < 0.15) push({ kind: "stage", stage: pick(["implement", "mob-review", "ship", "ci"]), cell: pick(["active", "done"]), from: "plan" });

    if (rnd() < 0.06) push({ kind: "reclaim", reason: pick(["cpu", "memory"]), cpuPercent: int(10, 90), memPercent: int(10, 90), procs: int(1, 9), killed: ["vitest", "tsc"], told: true, ...(rnd() < 0.5 && { action: pick(["sleep", "resume", "kill"]), command: "vitest run", sleptMs: int(1000, 90000) }) });

    if (rnd() < 0.08) push({ kind: "audit", action: "repo-unlock", target: "index.lock", ok: true });

    if (rnd() < 0.08) push({ kind: "request", event: pick(["approved", "denied", "ran", "refused"]), program: "git", tainted: false, ms: int(1, 900), exit: 0 });
  }

  if (seedPr) {
    const run = ws + "-run";
    const finding = (i: number) => ({ id: "f" + i, severity: pick(["change-requested", "nit", "future"]), category: "bug", file: "src/a.ts", line: i, summary: "a finding", outcome: "open" });
    push({
      kind: "review", repo: "overbridge", branch: ws, tree: "t" + ws, pr: 12, lines: 120, own: true, run, base: "main", trigger: "ship-pr", startedAt: t - 90000, wallMs: 90000, status: "ok", codeReview: true, panel: "guards", costUsd: 1.5, skipped: ["security"], skippedWhy: [{ name: "security", reason: "no signal" }],
      reviewers: [
        { name: "correctness", inScope: true, found: { changeRequested: 2, nit: 1, future: 0 }, kept: { changeRequested: 1, nit: 1, future: 0 }, status: "ok", startedAt: t - 90000, endedAt: t - 30000, ms: 60000, queueMs: 1000, model: "claude-sonnet-5-5", tokens: 9000, costUsd: 0.4, findings: [finding(1), finding(2)] },
        { name: "code-review", inScope: true, found: { changeRequested: 0, nit: 2, future: 1 }, kept: { changeRequested: 0, nit: 1, future: 1 }, status: "timed-out", effort: "medium" },
      ],
    });
    t += 1000;
    push({ kind: "review-outcome", run, outcomes: [{ id: "f1", outcome: "fixed" }, { id: "f2", outcome: "skipped" }] });
  }

  return r;
}

export function usageStore() {
  // SAFETY: each series starts empty and only receives records pushed below
  const series = { "@machine": [] as HistoryRecord[], "@limits": [] as HistoryRecord[], alpha: [] as HistoryRecord[], beta: [] as HistoryRecord[] };

  for (let t = NOW - 3 * DAY; t <= NOW; t += 15 * MIN) {
    series["@machine"].push({ kind: "machine-sample", at: t, ...(rnd() < 0.9 && { cpu: int(0, 100) }), ...(rnd() < 0.9 && { load1: int(0, 90) / 10 }), memUsedPercent: int(20, 90), memAvailKb: int(1e6, 8e6), memTotalKb: 16e6, swapUsedPercent: int(0, 30), ...(rnd() < 0.5 && { psiMemory: int(0, 20), psiCpu: int(0, 20), psiIo: int(0, 20) }) });

    if (rnd() < 0.5) series["@limits"].push({ kind: "limit-sample", at: t, fiveHour: { pct: int(0, 100), resetsAt: Math.floor((t + 2 * HOUR) / 1000) }, ...(rnd() < 0.8 && { weekly: { pct: int(0, 100), resetsAt: Math.floor((t + 2 * DAY) / 1000) } }) });

    for (const ws of ["alpha", "beta"] as const) series[ws].push({ kind: "usage-sample", at: t, rssKb: int(1e5, 4e6), cpu: int(0, 300), procs: int(1, 40) });
  }

  return series;
}

/** A generated record as the store type; the generator only builds shapes `HistoryRecord` lists. */
export function asRecord(record: HistoryRecord | Rec): HistoryRecord {
  // SAFETY: every generated object carries a `kind` and an `at` and only the fields that kind lists.
  return record as HistoryRecord;
}

export function errors(): HistoryRecord[] {
  return [0, 1, 2, 3].map((i) => asRecord({ kind: "engine-error", at: NOW - i * 5 * HOUR, fp: "fp" + (i % 2), component: "server", message: "boom " + (i % 2), frame: "run server.ts", count: int(1, 5), ...(i === 1 && { ws: "alpha", fatal: true, op: { cmd: "gh", exit: 1, ms: 40 } }) }));
}

