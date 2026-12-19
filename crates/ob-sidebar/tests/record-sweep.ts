// Records tests/golden/sweep.json from the TypeScript sweep trigger: run it from the repo root with `bun run crates/ob-sidebar/tests/record-sweep.ts`.
import { writeFileSync } from "node:fs";
import { createSweepTrigger } from "../../../src/sweep-trigger";

type Answer = boolean | "throw";
type Step = { now: number; answer?: Answer };

const scripts: Step[][] = [
  [{ now: 0 }, { now: 1000 }, { now: 11000 }],
  [{ now: 0, answer: true }, { now: 5000 }, { now: 10000 }, { now: 20000 }],
  [{ now: 0, answer: false }, { now: 5000 }, { now: 10000, answer: true }, { now: 25000 }],
  [{ now: 0, answer: "throw" }, { now: 9999 }, { now: 10000, answer: false }, { now: 20000, answer: "throw" }, { now: 30000 }],
];

const sweep = async (steps: Step[]) => {
  let pending: Answer | undefined;
  let asked = 0;
  let claimed = 0;
  let now = 0;
  const trigger = createSweepTrigger({
    serverOwns: async () => {
      asked += 1;
      if (pending === "throw") throw new Error("down");

      return pending === true;
    },
    claim: () => {
      claimed += 1;

      return true;
    },
    start: () => {},
    now: () => now,
  });
  const out: { asked: number; claimed: number }[] = [];

  for (const step of steps) {
    now = step.now;
    if (step.answer !== undefined) pending = step.answer;
    const before = { asked, claimed };
    trigger();
    await new Promise((resolve) => setTimeout(resolve, 0));
    out.push({ asked: asked - before.asked, claimed: claimed - before.claimed });
  }

  return out;
};

const cases = await Promise.all(scripts.map(async (steps) => ({ steps, turns: await sweep(steps) })));

writeFileSync(new URL("./golden/sweep.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
