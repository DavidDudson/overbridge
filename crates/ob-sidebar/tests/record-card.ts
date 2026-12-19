// Records tests/golden/card.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/record-card.ts`.
import { writeFileSync } from "node:fs";
import { type Entry, entryHeight, entryLines, headerFor, Section, startsLane } from "../../../src/sidebar";

const NOW = 1_800_000_000_000;
Date.now = () => NOW;

let seed = 777;
const next = (n: number): number => {
  seed = (seed * 1103515245 + 12345) % 2147483648;

  return Math.floor(seed / 7) % n;
};
const pick = <T>(items: readonly T[]): T => items[next(items.length)]!;

const BAR = [
  { glyph: "▰", color: "green" },
  { glyph: "▰", color: "blue" },
  { glyph: "·", color: "grey" },
  { glyph: "▱", color: "yellow" },
] as const;
const LABELS = ["ws", "#12 fix the build", "ENG-123 a much longer title that has to wrap over several rows of the card", "日本語 title 🙂", "supercalifragilisticexpialidocious-name", "@root"];
const STATES = [undefined, "busy", "idle", "done", "empty", "end", "waiting", "bg"] as const;
const STATUSES = ["conflict", "failing", "pending", "blocked", "mergeable", "merged", "closed", "unknown"] as const;
const ICONS = [
  { icon: "A", alt: "B", color: "red", rank: 0 },
  { icon: "C", color: "yellow", rank: 3 },
  { icon: "D", alt: "E", color: "green", rank: 5 },
] as const;
const SINCE = [undefined, 5_000, 125_000, 3_700_000];

const entry = (): Entry => {
  const section = pick(Object.values(Section));
  const e: Entry = { tab: `t${next(3)}`, section, glyph: pick(["G", "●", "🙂"]), label: pick(LABELS), state: pick(STATES) };
  const age = pick(SINCE);

  if (age !== undefined) e.since = NOW - age;

  if (next(3) === 0) e.itemId = pick(["#12", "ENG-123"]);

  if (next(3) === 0) e.progress = { cells: {} as never, current: pick(["plan", "check", "ci", "merged"]) as never, mergeable: next(5) === 0, closed: false, text: "t", bar: [...BAR].slice(0, 1 + next(4)) };

  if (next(3) === 0) e.task = pick(["check fixes · lint", "implement (stack 2/3)"]);

  if (next(3) === 0) e.prs = Array.from({ length: next(4) }, (_, n) => ({ number: 10 + n, status: pick(STATUSES) }));

  if (next(4) === 0) e.stacks = [{ prs: [11, 12, 13], current: 12, reached: next(2) ? { 11: "✓" } : {} }];

  if (next(4) === 0) e.receipt = pick([{ ms: 850, edits: 0, errors: 0 }, { ms: 4_250, edits: 1, errors: 0 }, { ms: 134_000, edits: 3, errors: 1 }, { ms: 3_725_000, edits: 0, errors: 2 }]);

  if (next(4) === 0) e.gauge = pick([{ pct: 0, compacted: false }, { pct: 62, compacted: true }, { pct: 100, compacted: false }]);

  if (next(4) === 0) e.badge = { count: next(4), icons: [...ICONS].slice(0, next(4)).map((i) => ({ ...i })), ...(next(3) === 0 ? { summary: "3 PRs need you now" } : {}), ...(next(2) ? { at: NOW + 500 * next(4) } : {}) } as never;

  if (next(5) === 0) e.counts = pick([{ watching: 0, needsYou: 0, kinds: [] }, { watching: 2, needsYou: 0, kinds: [] }, { watching: 2, needsYou: 3, kinds: [["plan", 2], ["CI", 1]] }] as never);

  if (next(5) === 0) e.priorityIcon = pick(["▲", "\x1b[31m▼"]);

  if (next(6) === 0) e.stale = true;

  if (next(4) === 0) e.at = NOW + 500 * next(4);

  if (next(8) === 0) e.fault = "bad cache\nsecond line that is long";

  if (next(10) === 0) e.error = "rm failed";

  if (next(10) === 0) e.unsaved = true;

  if (next(8) === 0) e.idleHint = "idle 9d: icebox it";

  if (next(6) === 0) e.group = pick(["alpha", "beta"]);

  if (next(5) === 0) e.decor = { sort: {}, group: {}, badges: [{ text: "x1" }, { text: "build 12", color: "red" }].slice(0, 1 + next(2)) } as never;

  if (next(8) === 0) e.cleanup = "no PR to ship";

  return e;
};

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

writeFileSync(new URL("./golden/card.json", import.meta.url), `${JSON.stringify({ cases, lists })}\n`);
