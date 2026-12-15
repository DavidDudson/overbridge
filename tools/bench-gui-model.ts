/**
 * The TypeScript side of `crates/ob-view/examples/bench.rs`: p50 of building the sidebar model (parse, build,
 * serialize) for 25 workspaces over the same input. `bun tools/bench-gui-model.ts`.
 */
import type { AgentRecord, TurnSummary } from "../src/agent-state";
import { sidebarModel } from "../src/gui-model";
import type { State } from "../src/state";

const WORKSPACES = 25;
const RUNS = 2000;

const entries = <Value>(make: (n: number) => Value): Record<string, Value> => Object.fromEntries(Array.from({ length: WORKSPACES }, (_, n) => [`ws${n}`, make(n)]));

const state: State = { version: 1, workspaces: entries((n) => ({ created: "2026-01-01T00:00:00.000Z", repos: { app: { branch: `feat/${n}-x`, pr: n }, lib: {} } })) };
const agents: Record<string, AgentRecord> = entries(() => ({ state: "busy", since: 1_760_000_000_000, goal: "fixing a bug", action: "Edit", actionSince: 1_760_000_004_000, agents: 0 }));
const turns: Record<string, TurnSummary> = entries(() => ({ startedAt: 1_760_000_000_000, endedAt: 1_760_000_003_000, edits: 3, errors: 0 }));
const text = JSON.stringify({ state, agents, turns });

const micros: number[] = [];
let bytes = 0;

for (let i = 0; i < RUNS; i++) {
  const start = performance.now();
  const input = JSON.parse(text) as { state: State; agents: Record<string, AgentRecord>; turns: Record<string, TurnSummary> };

  bytes = JSON.stringify(sidebarModel(input.state, input.agents, input.turns)).length;
  micros.push(Math.round((performance.now() - start) * 1000));
}

micros.sort((a, b) => a - b);
console.log(`sidebar, ${WORKSPACES} workspaces: p50 ${micros[RUNS >> 1]} us, p95 ${micros[Math.floor(RUNS * 0.95)]} us, ${bytes} bytes out`);
