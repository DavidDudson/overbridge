/**
 * Golden fixtures for the GUI view models: `proto/fixtures/gui/<schema>.<case>.json`, built by `src/gui-model.ts` from
 * synthetic inputs (no real prompt, command or repo text). `bun tools/gui-fixtures.ts` rewrites them;
 * `test/gui-model.test.ts` fails on a stale file and validates each against `proto/schemas`, and
 * `crates/ob-proto/tests/gui.rs` reads the same files as the Rust types.
 */
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { JsonValue } from "../src/json";
import type { AgentRecord } from "../src/agent-state";
import type { FindingsStats, StatsRow } from "../src/findings";
import { toJson } from "./proto-fixtures";
import { agentModel, GUI_SCHEMA_VERSION, prsModel, requestsModel, reviewModel, sidebarModel, statsModel, topModel, turnsModel, worklistModel } from "../src/gui-model";
import type { PrRow } from "../src/pr-rows";
import type { RequestRecord } from "../src/request-store";
import { Status } from "../src/request-store";
import type { LocalReviewRow } from "../src/local-review";
import type { State } from "../src/state";
import type { TopCache } from "../src/top";
import type { RingTurn } from "../src/turn-snapshot";
import type { WorklistCache } from "../src/worklist-data";

export const GUI_FIXTURES_DIR = join(import.meta.dir, "..", "proto", "fixtures", "gui");
export const GUI_INPUT_DIR = join(import.meta.dir, "..", "proto", "fixtures", "gui-input");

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

/** What the fixtures are built from, so a test can serve the same data through the server's readers. */
export const GUI_SAMPLES = { at: AT, state, busy, waiting, turnSummary, top, worklist, prRows, findings, ring, requests, reviewRows, idle: [{ ws: "ws9", idleDays: 20 }], idleDays: 14 };

const bareState: State = { version: 1, workspaces: { ws3: { created: "2026-01-01T00:00:00.000Z", repos: { app: {} } }, ws4: { created: "2026-01-02T00:00:00.000Z", repos: {}, iceboxed: { since: "2026-01-03T00:00:00.000Z" } } } };

/** What each model fixture is built from (`<schema>.<case>`), so the Rust builders replay input to output. */
export function guiInputs(): Record<string, JsonValue> {
  const out = {
    "gui-sidebar.full": { state, agents: { ws1: busy, ws2: waiting }, turns: { ws1: turnSummary } },
    "gui-sidebar.empty": { state: { version: 1, workspaces: {} }, agents: {}, turns: {} },
    "gui-sidebar.bare": { state: bareState, agents: {}, turns: {} },
    "gui-agent.waiting": { ws: "ws2", agent: waiting, turn: { startedAt: AT - 20_000, errors: 1 } },
    "gui-top.full": { ws: "ws1", cache: top },
    "gui-top.empty": { ws: "ws2", cache: { at: AT, links: [] } },
    "gui-worklist.full": { cache: worklist },
    "gui-worklist.empty": { cache: { at: 0, rows: [], notes: [] } },
    "gui-prs.full": { kind: "prs", at: AT, rows: prRows },
    "gui-prs.empty": { kind: "reviews", at: 0, rows: [] },
    "gui-turns.full": { ws: "ws1", ring },
    "gui-requests.full": { rows: requests },
    "gui-requests.empty": { rows: [] },
    "gui-review.full": { rows: reviewRows },
    "gui-review.empty": { rows: [] },
  };

  return Object.fromEntries(Object.entries(out).map(([k, v]) => [k, toJson(v)]));
}

/** Fixture name (`<schema>.<case>`) to its JSON, in a stable order. */
export function guiFixtures(): Record<string, JsonValue> {
  const out = {
    "gui-hello.current": { schemaVersion: GUI_SCHEMA_VERSION },
    "gui-changed.top": { key: "top:ws1" },
    "gui-sidebar.full": sidebarModel(state, { ws1: busy, ws2: waiting }, { ws1: turnSummary }),
    "gui-sidebar.empty": sidebarModel({ version: 1, workspaces: {} }, {}, {}),
    "gui-sidebar.bare": sidebarModel(bareState, {}, {}),
    "gui-agent.waiting": agentModel("ws2", waiting, { startedAt: AT - 20_000, errors: 1 }),
    "gui-top.full": topModel("ws1", top),
    "gui-top.empty": topModel("ws2", { at: AT, links: [] }),
    "gui-worklist.full": worklistModel(worklist),
    "gui-worklist.empty": worklistModel({ at: 0, rows: [], notes: [] }),
    "gui-prs.full": prsModel("prs", AT, prRows),
    "gui-prs.empty": prsModel("reviews", 0, []),
    "gui-stats.full": statsModel(AT, 14, [{ ws: "ws9", idleDays: 20 }], findings),
    "gui-turns.full": turnsModel("ws1", ring),
    "gui-requests.full": requestsModel(requests),
    "gui-requests.empty": requestsModel([]),
    "gui-review.full": reviewModel(reviewRows),
    "gui-review.empty": reviewModel([]),
  };

  return Object.fromEntries(Object.entries(out).map(([k, v]) => [k, toJson(v)]));
}

export const guiFixtureText = (json: JsonValue) => JSON.stringify(json, null, 2) + "\n";

if (import.meta.main) {
  rmSync(GUI_FIXTURES_DIR, { recursive: true, force: true });
  mkdirSync(GUI_FIXTURES_DIR, { recursive: true });

  const fixtures = guiFixtures();

  for (const [name, json] of Object.entries(fixtures)) writeFileSync(join(GUI_FIXTURES_DIR, `${name}.json`), guiFixtureText(json));
  console.log(`recorded ${Object.keys(fixtures).length} gui fixtures in ${GUI_FIXTURES_DIR}`);

  rmSync(GUI_INPUT_DIR, { recursive: true, force: true });
  mkdirSync(GUI_INPUT_DIR, { recursive: true });

  const inputs = guiInputs();

  for (const [name, json] of Object.entries(inputs)) writeFileSync(join(GUI_INPUT_DIR, `${name}.json`), guiFixtureText(json));
  console.log(`recorded ${Object.keys(inputs).length} gui inputs in ${GUI_INPUT_DIR}`);
}
