// Records tests/golden/card.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-card.ts`.
import { writeFileSync } from "node:fs";
import { entryHeight, entryLines, headerFor, Section, startsLane } from "../../../../src/sidebar";
import { entry, next, NOW, pick } from "./record-entries";

const CASES = 1200;
const cases = Array.from({ length: CASES }, () => {
  const e = entry();
  const index = pick([0, 1, 8, 9, 12]);
  const selected = next(3) === 0;
  const inner = pick([1, 6, 12, 20, 28, 40]);
  const kind = next(4);
  const view =
    kind === 0
      ? { compact: true }
      : kind === 1
        ? { expanded: { tab: e.tab, toolCalls: pick([undefined, [], [{ label: "Bash", at: NOW - 5_000 }, { label: "Edit", at: NOW - 125_000 }]]), now: NOW } }
        : {};

  return { entry: e, index, selected, inner, view, now: NOW, lines: entryLines(e, index, selected, inner, view), height: entryHeight(e, index, inner, view) };
});

const lists = Array.from({ length: 200 }, () => {
  const list = Array.from({ length: 1 + next(5) }, entry);

  return { list, starts: list.map((_, i) => startsLane(list, i)), headers: list.map((e) => (e.section === Section.Orchestration ? null : headerFor(e, 30))) };
});

writeFileSync(new URL("./card.json", import.meta.url), `${JSON.stringify({ cases, lists })}\n`);
