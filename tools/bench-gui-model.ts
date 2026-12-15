/**
 * The TypeScript side of `crates/ob-view/examples/bench.rs`: p50 of building the sidebar, prs and turns models (parse,
 * build, serialize) over the same inputs. `bun tools/bench-gui-model.ts`.
 */
import type { AgentRecord, TurnSummary } from "../src/agent-state";
import { prsModel, sidebarModel, turnsModel } from "../src/gui-model";
import type { PrRow } from "../src/pr-rows";
import type { RingTurn } from "../src/turn-snapshot";
import type { State } from "../src/state";

const WORKSPACES = 25;
const RUNS = 2000;
const ROWS = 50;

const entries = <Value>(make: (n: number) => Value): Record<string, Value> => Object.fromEntries(Array.from({ length: WORKSPACES }, (_, n) => [`ws${n}`, make(n)]));

const state: State = { version: 1, workspaces: entries((n) => ({ created: "2026-01-01T00:00:00.000Z", repos: { app: { branch: `feat/${n}-x`, pr: n }, lib: {} } })) };
const agents: Record<string, AgentRecord> = entries(() => ({ state: "busy", since: 1_760_000_000_000, goal: "fixing a bug", action: "Edit", actionSince: 1_760_000_004_000, agents: 0 }));
const turns: Record<string, TurnSummary> = entries(() => ({ startedAt: 1_760_000_000_000, endedAt: 1_760_000_003_000, edits: 3, errors: 0 }));
const text = JSON.stringify({ state, agents, turns });

const prRow = (n: number) => ({ repo: "app", number: n, title: `feat: x ${n}`, url: `https://example.test/app/pull/${n}`, author: "dev", draft: false, updatedAt: "2026-01-04T00:00:00Z", mergeable: "MERGEABLE", humanThreads: 1, branch: "feat/b", base: "main", ci: "success", decision: "APPROVED" });
const prsText = JSON.stringify({ kind: "prs", at: 1_760_000_000_000, rows: Array.from({ length: ROWS }, (_, n) => prRow(n)) });

const files = [
  { repo: "app", path: "src/a.ts", added: 3, deleted: 1 },
  { repo: "app", path: "src/b.ts", added: 9, deleted: 2 },
  { repo: "lib", path: "x.ts", added: 1, deleted: 0 },
  { repo: "lib", path: "y.ts", added: 4, deleted: 4 },
  { repo: "app", path: "z.ts", added: 2, deleted: 2 },
];

const turnsText = JSON.stringify({ ws: "ws1", ring: Array.from({ length: ROWS }, (_, n) => ({ at: n, start: { app: "abc", lib: "def" }, end: { app: "123", lib: "456" }, prompt: `fix the bug ${n}`, endedAt: n, files })) });

/** The p50 and p95 in microseconds of parsing `input`, building a model from it and serializing it. */
function measure<Model extends object>(input: string, build: (parsed: never) => Model): [number, number, number] {
  const micros: number[] = [];
  let bytes = 0;

  for (let i = 0; i < RUNS; i++) {
    const start = performance.now();

    // SAFETY: each caller passes the text of the value its own `build` is typed to take.
    bytes = JSON.stringify(build(JSON.parse(input) as never)).length;
    micros.push(Math.round((performance.now() - start) * 1000));
  }

  micros.sort((a, b) => a - b);

  return [micros[RUNS >> 1] ?? 0, micros[Math.floor(RUNS * 0.95)] ?? 0, bytes];
}

const rows: [string, [number, number, number]][] = [
  ["sidebar, 25 workspaces", measure(text, (p: { state: State; agents: Record<string, AgentRecord>; turns: Record<string, TurnSummary> }) => sidebarModel(p.state, p.agents, p.turns))],
  ["prs, 50 rows", measure(prsText, (p: { kind: "prs"; at: number; rows: PrRow[] }) => prsModel(p.kind, p.at, p.rows))],
  ["turns, 50 turns", measure(turnsText, (p: { ws: string; ring: RingTurn[] }) => turnsModel(p.ws, p.ring))],
];

for (const [label, [p50, p95, bytes]] of rows) console.log(`${label}: p50 ${p50} us, p95 ${p95} us, ${bytes} bytes out`);
