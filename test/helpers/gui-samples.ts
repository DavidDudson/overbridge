/**
 * Synthetic inputs (no real prompt, command or repo text) the GUI tests serve through the server's readers, and the frozen
 * view-model fixtures in `proto/fixtures/gui`: hand-edited source of truth. `test/gui-model.test.ts` and `test/gui-views.test.ts` hold
 * the TypeScript builders to them, and `crates/ob-proto/tests/gui.rs` and `crates/ob-view/tests/golden.rs` hold the Rust ones.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { AgentRecord } from "../../src/agent-state";
import type { FindingsStats, StatsRow } from "../../src/findings";
import type { JsonValue } from "../../src/json";
import type { PrRow } from "../../src/pr-rows";
import type { RequestRecord } from "../../src/request-store";
import { Status } from "../../src/request-store";
import type { LocalReviewRow } from "../../src/local-review";
import type { State } from "../../src/state";
import type { TopCache } from "../../src/top";
import type { RingTurn } from "../../src/turn-snapshot";
import type { WorklistCache } from "../../src/worklist-data";

export const GUI_FIXTURES_DIR = join(import.meta.dir, "..", "..", "proto", "fixtures", "gui");

const AT = 1_760_000_000_000;
const busy: AgentRecord = { state: "busy", since: AT - 5_000, goal: "fixing a bug", action: "Edit", actionSince: AT - 1_000, agents: 0 };
const waiting: AgentRecord = { state: "waiting", since: AT - 9_000, tool: "Bash", agents: 0 };

const state: State = {
  version: 1,
  workspaces: {
    ws1: { created: "2026-01-01T00:00:00.000Z", repos: { app: { branch: "feat/1-x", pr: 7 }, lib: {} } },
    ws2: { created: "2026-01-02T00:00:00.000Z", repos: {}, iceboxed: { since: "2026-01-03T00:00:00.000Z", reason: "blocked", blocked: { on: { ws: "ws1" } } } },
  },
};

const row = (key: string, n: number): StatsRow => ({ key, findings: 4 * n, actioned: 2 * n, notActioned: n, pending: n, byReason: n > 0 ? { "incorrect-claim": n } : {}, overlapping: n, unique: 3 * n, ignored: 0, noise: n, decided: 3 * n, uniqueActioned: n });

const findings: FindingsStats = {
  total: 8,
  crossSource: 2,
  sources: [row("panel", 1), row("copilot", 1)],
  reviewers: [row("persona-a", 1)],
  categories: [row("correctness", 1)],
  matrix: { sources: ["panel", "copilot"], cells: [[4, 2], [2, 4]] },
  sets: [{ key: "copilot+panel", issues: 2 }],
  reasons: [{ reason: "incorrect-claim", n: 1 }],
};

const pr: PrRow = { repo: "app", number: 7, title: "feat: x", url: "https://example.test/app/pull/7", author: "dev", draft: false, updatedAt: "2026-01-04T00:00:00Z" };

const request: RequestRecord = {
  v: 1,
  id: "0123456789abcdef0123456789abcdef",
  argv: ["sudo", "ls"],
  argvKey: "k",
  cwd: "/w/ws1/app",
  ws: "ws1",
  why: "needs root",
  tainted: true,
  taint: ["web"],
  createdAt: AT,
  expiresAt: AT + 60_000,
  timeoutMs: 1000,
  status: Status.Manual,
  digest: "d1",
};

const turnSummary = { startedAt: AT - 5_000, endedAt: AT - 2_000, edits: 3, errors: 0 };

const top: TopCache = {
  at: AT,
  headline: "ENG-1: do it",
  title: "do it",
  links: [
    { label: "ENG-1", url: "https://example.test/ENG-1", item: { id: "ENG-1", title: "do it", status: "In Progress" } },
    { label: "app#7", url: "https://example.test/app/pull/7", status: "pending", pr: { repo: "app", number: 7, title: "feat: x", draft: false, dir: "/w/ws1/app", stack: [7, 8], layer: { n: 1, of: 2 }, humanThreads: 1, checksPending: true, decision: "APPROVED", behind: true } },
  ],
  buttons: { "app/open": { text: "open", color: "green" } },
  message: "gh slow",
};

const worklist: WorklistCache = {
  at: AT,
  rows: [
    { repo: "app", id: "1", title: "first", url: "https://example.test/1", status: "todo", labels: ["bug"], blockedBy: [], updatedAt: "2026-01-04T00:00:00Z" },
    { repo: "app", repos: ["app", "lib"], id: "2", title: "second", url: "https://example.test/2", status: "in-progress", labels: [], blockedBy: ["app#1"], parent: "app#1", epic: "app#1", epicTitle: "epic", priority: 0, type: "Story", updatedAt: "2026-01-05T00:00:00Z" },
  ],
  notes: ["lib: not readable"],
};

const prRows: PrRow[] = [pr, { ...pr, number: 8, draft: true, mergeable: "CONFLICTING", mergeState: "DIRTY", humanThreads: 2, botThreads: 1, branch: "feat/b", base: "feat/a", ci: "failure", failing: ["lint"], decision: "CHANGES_REQUESTED", reviewRequested: true, queued: true, autoMerge: false, merged: false }];

const ring: RingTurn[] = [
  { at: AT - 9_000, start: {}, end: {}, prompt: "fix the bug", endedAt: AT - 2_000, files: [{ repo: "app", path: "src/a.ts", added: 3, deleted: 1 }] },
  { at: AT, start: {} },
];

const requests: RequestRecord[] = [request, { ...request, id: "fedcba9876543210fedcba9876543210", status: Status.Pending, tainted: false, taint: [], kind: "permission" }];

const reviewRows: LocalReviewRow[] = [{ ws: "ws1", summary: "ready", since: "2026-01-04T00:00:00.000Z", claims: ["app:feat/1-x"], iceboxed: false, risks: [{ repo: "app", file: "src/a.ts", lines: [3, 9], why: "locking" }] }];

/** What the fixtures were built from, so a test can serve the same data through the server's readers. */
export const GUI_SAMPLES = { at: AT, state, busy, waiting, turnSummary, top, worklist, prRows, findings, ring, requests, reviewRows, idle: [{ ws: "ws9", idleDays: 20 }], idleDays: 14 };


/** Fixture name (`<schema>.<case>`) to its frozen JSON. */
export function guiFixtures(): Record<string, JsonValue> {
  // SAFETY: each file is the JSON a model serializes to
  return Object.fromEntries(readdirSync(GUI_FIXTURES_DIR).toSorted().map((f) => [f.replace(/\.json$/, ""), JSON.parse(readFileSync(join(GUI_FIXTURES_DIR, f), "utf8")) as JsonValue]));
}
