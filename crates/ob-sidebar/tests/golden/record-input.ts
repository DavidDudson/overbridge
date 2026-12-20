// Records tests/golden/input.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-input.ts`.
import { writeFileSync } from "node:fs";
import { hitsHelpHint, helpKeyStep } from "../../../../src/help-panel";
import { commitDigit, entryAt, killStep, parseStart, stepFor, targetFor } from "../../../../src/sidebar";
import { ORCHESTRATION_TABS, orchestrationTab } from "../../../../src/orchestration";
import type { Input } from "../../../../src/term";
import { entry, next, pick } from "./record-entries";

const KEYS = ["up", "down", "left", "right", "h", "j", "k", "l", "0", "1", "2", "3", "5", "9", "x", "escape", "?", "enter"];
const input = (maxRow: number) => (next(4) === 0 ? { kind: "click" as const, col: next(12), row: next(maxRow) } : { kind: "key" as const, key: pick(KEYS) });

const layouts = Array.from({ length: 400 }, () => {
  const heights = Array.from({ length: next(30) }, () => 1 + next(5));
  const pinned = next(3) === 0 ? Math.min(next(4), heights.length) : 0;
  const rows = next(40);
  const offset = next(Math.max(1, heights.length - pinned));
  const current = next(heights.length + 2) - 1;
  const pending = pick(["", "", "1", "2", "9"]);
  const given = input(60);
  const layout = { offset, heights, rows, pinned };

  return { layout, current, pending, input: given, target: targetFor(given, current, layout) ?? null, step: stepFor(given, current, layout, pending) };
});

const entryAts = Array.from({ length: 300 }, () => {
  const heights = Array.from({ length: next(12) }, () => 1 + next(5));
  const args = { row: next(50), offset: next(Math.max(1, heights.length)), heights, rows: next(30), top: next(3) };

  return { ...args, out: entryAt(args.row, args.offset, heights, args.rows, args.top) ?? null };
});

const digits = Array.from({ length: 200 }, () => {
  const list = Array.from({ length: next(25) }, entry).sort((a, b) => Number(b.section === "orchestration") - Number(a.section === "orchestration"));
  const own = list.length && next(5) ? pick(list).tab : "elsewhere";
  const focused = pick([own, own, undefined, "other"]);
  const pending = pick(["1", "2", "12", "7", "30", "0"]);

  return { tabs: list.map((e) => ({ tab: e.tab, section: e.section })), own, focused: focused ?? null, pending, out: commitDigit(pending, list, own, focused) ?? null };
});

const PROMPTS = ["", "  ", "123", "repo 123", "a b c", " repo   ENG-1 ", "x"].flatMap((text) => [{ text }, { text, id: "ENG-9" }]);
const HOLDS = [[], ["only"], ["one", "two"]];
const starts = PROMPTS.flatMap((prompt) => HOLDS.map((holds) => ({ prompt, holds, out: parseStart(prompt, holds) })));

const kills = ["ws1", "x-2", ORCHESTRATION_TABS[0]!.tab, ORCHESTRATION_TABS[1]!.tab].flatMap((ws) => [undefined, 1000, 5000, 9000].flatMap((armed) => [1000, 5999, 6000, 6001, 10000].map((now) => ({ ws, orchestration: orchestrationTab(ws) !== undefined, armed: armed ?? null, now, out: killStep(ws, armed, now) }))));

const keyInput = (key: string): Input => ({ kind: "key", key });
const helps = [true, false].flatMap((open) => [10, 24].flatMap((height) => [...KEYS, "j"].map((key) => ({ open, height, input: keyInput(key), out: helpKeyStep(open, keyInput(key), height) })).concat(Array.from({ length: 40 }, () => { const click: Input = { kind: "click", col: next(14), row: next(height + 1) }; return { open, height, input: click, out: helpKeyStep(open, click, height) }; }))));
const hints = Array.from({ length: 60 }, () => { const a = { col: next(14), row: next(12), height: 10 + next(3) }; return { ...a, out: hitsHelpHint(a.col, a.row, a.height) }; });

writeFileSync(new URL("./input.json", import.meta.url), `${JSON.stringify({ layouts, entryAts, digits, starts, kills, helps, hints })}\n`);
