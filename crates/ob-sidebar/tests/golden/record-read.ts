// Records tests/golden/read.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-read.ts`.
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { recentlyFinished } from "../../../../src/cleanup-log";
import { createFinisher, type Finish, finishOf, type FinishFacts } from "../../../../src/finish";
import { readLimits } from "../../../../src/limits";
import { next, NOW, pick } from "./record-entries";

const WS = ["a", "b", "c", "d", "e", "f", "g"];
const flag = () => next(2) === 0;
const facts = (): FinishFacts => ({ clean: flag(), prsOpen: flag(), merged: next(3) === 0, ahead: flag(), openProposals: pick([0, 0, 0, 1, 2]) });

const finishOfCases = Array.from({ length: 80 }, () => {
  const given = facts();

  return { facts: given, out: finishOf(given) };
});

const finisher = Array.from({ length: 60 }, () => {
  const steps = Array.from({ length: 1 + next(8) }, () => ({
    stopped: WS.filter(() => next(2) === 0),
    nowMs: NOW + next(100_000),
    facts: Object.fromEntries(WS.map((ws) => [ws, next(5) === 0 ? null : facts()])),
  })).map((step, index, all) => ({ ...step, nowMs: NOW + all.slice(0, index + 1).reduce((total, one) => total + one.nowMs - NOW, 0) / 3 | 0 }));
  let current = steps[0]!;
  const judge = createFinisher({
    now: () => current.nowMs,
    facts: (ws) => {
      const read = current.facts[ws];

      if (read === null || read === undefined) throw new Error("git cannot read it");

      return read;
    },
  });
  const outs = steps.map((step) => {
    current = step;

    return Object.fromEntries([...judge(step.stopped)].sort(([left], [right]) => (left < right ? -1 : 1)) as [string, Finish][]);
  });

  return { steps, outs };
});

const record = (ws: string, outcome: string) => ({ ws, label: ws, atMs: NOW - next(1000), outcome, cause: "merged" });
const finished = Array.from({ length: 100 }, () => {
  const log = Array.from({ length: next(14) }, () => record(pick(WS), pick(["removed", "removed", "failed"])));
  const live = WS.filter(() => next(4) === 0);

  return { log, live, out: recentlyFinished(log as never, new Set(live)) };
});

const dir = mkdtempSync(join(tmpdir(), "limits-"));
const TEXTS = [
  "{}",
  "[]",
  "null",
  "not json",
  '{"at": 5}',
  '{"at": "x", "fiveHour": {"pct": 1, "resetsAt": 2}}',
  '{"at": 9, "fiveHour": {"pct": 42, "resetsAt": 1800000000}, "weekly": {"pct": 62.5, "resetsAt": 1800200000}}',
  '{"fiveHour": {"pct": 1}, "weekly": {"resetsAt": 3}}',
  '{"fiveHour": [], "weekly": 4}',
  '{"fiveHour": {"pct": "1", "resetsAt": 2}}',
];
const limits = TEXTS.map((text, index) => {
  const path = join(dir, `l${index}.json`);

  writeFileSync(path, text);

  return { text, out: readLimits(path) ?? null };
});

writeFileSync(new URL("./read.json", import.meta.url), `${JSON.stringify({ finishOfCases, finisher, finished, limits })}\n`);
