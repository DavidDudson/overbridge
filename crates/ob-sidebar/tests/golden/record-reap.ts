// Records tests/golden/reap.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-reap.ts`.
import { writeFileSync } from "node:fs";
import { createReaper, type ReapCandidate } from "../../../../src/auto-remove";
import { ORCHESTRATION_TABS, isOrchestrationTab } from "../../../../src/orchestration";
import { next, NOW, pick } from "./record-entries";

const WS = ["a", "b", "c", "d", "e", "f", ...ORCHESTRATION_TABS.map((t) => t.tab).slice(0, 2)];
const OUTCOMES = [true, true, false, "throw"] as const;
type Outcome = (typeof OUTCOMES)[number];

const scenarios = Array.from({ length: 80 }, () => {
  let at = NOW;
  const steps = Array.from({ length: 1 + next(8) }, () => {
    at += pick([0, 1_000, 9_000, 11_000, 40_000]);

    return {
      nowMs: at,
      candidates: WS.filter(() => next(3) !== 0).map((tab) => ({ tab, ...(next(8) === 0 ? { error: "boom" } : {}), ...(next(8) === 0 ? { fault: "bad" } : {}), ...(next(8) === 0 ? { admin: true } : {}) }) as ReapCandidate),
      ended: Object.fromEntries(WS.map((ws) => [ws, pick<Outcome>(OUTCOMES)])),
      clean: Object.fromEntries(WS.map((ws) => [ws, pick<Outcome>(OUTCOMES)])),
      proposals: Object.fromEntries(WS.map((ws) => [ws, pick([0, 0, 0, 1, "throw"] as const)])),
      removal: Object.fromEntries(WS.map((ws) => [ws, pick(["ok", "ok", "throw"] as const)])),
    };
  });
  let current = steps[0]!;
  const removed: string[] = [];
  const calls: string[] = [];
  const read = <T>(table: Record<string, T | "throw">, ws: string, what: string): T => {
    calls.push(`${what}:${ws}`);
    const value = table[ws];

    if (value === "throw" || value === undefined) throw new Error(`${what} failed for ${ws}`);

    return value;
  };
  const reap = createReaper({
    now: () => current.nowMs,
    endedForGood: (ws) => read(current.ended, ws, "ended"),
    gitClean: (ws) => read(current.clean, ws, "clean"),
    openProposals: (ws) => read(current.proposals, ws, "proposals"),
    remove: (ws) => {
      calls.push(`remove:${ws}`);

      if (current.removal[ws] === "throw") throw new Error(`remove failed for ${ws}`);
      removed.push(ws);

      return undefined;
    },
  });
  const outs = steps.map((step) => {
    current = step;
    removed.length = 0;
    calls.length = 0;
    const out = reap(step.candidates);

    return { unsaved: [...out.unsaved].sort(), faults: Object.fromEntries([...out.faults].sort(([left], [right]) => (left < right ? -1 : 1))), removed: [...removed], calls: [...calls] };
  });

  return { steps: steps.map((step) => ({ ...step, candidates: step.candidates.map((c) => ({ ...c, orchestration: isOrchestrationTab(c.tab) })) })), outs };
});

writeFileSync(new URL("./reap.json", import.meta.url), `${JSON.stringify({ scenarios })}\n`);
