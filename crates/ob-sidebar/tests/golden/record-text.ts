// Records tests/golden/text.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-text.ts`.
import { writeFileSync } from "node:fs";
import { badgedRow, durationText, type Entry, Section, statusFor, wrapText } from "../../../../src/sidebar";
import type { StateCard } from "../../../../src/state-card";

const NOW = 1_800_000_000_000;
Date.now = () => NOW;

let seed = 12345;
const next = (n: number): number => {
  seed = (seed * 1103515245 + 12345) % 2147483648;

  return Math.floor(seed / 7) % n;
};
const pick = <T>(items: readonly T[]): T => items[next(items.length)]!;

const card = (key: string, kind: string, text: string, color: string, chips: string[] = []): StateCard => ({
  headline: { key, class: kind, glyph: "g", color, text },
  chips: chips.map((chip) => ({ key: "chip", class: "rest", glyph: "g", color: "grey", text: chip })),
  pending: [],
});

const CARDS: (StateCard | undefined)[] = [
  undefined,
  card("run.working", "running", "working on it", "blue"),
  card("run.working", "running", "working on it", "blue", ["2 PRs", "CI"]),
  card("pending.plan", "pending", "plan to approve", "yellow", ["queued"]),
  card("failure.ci", "failure", "CI failing", "red"),
  card("wait.check", "waiting", "waiting on checks", "nocolour"),
  card("rest.merged", "rest", "merged", "green"),
];

const BAR = [
  { glyph: "▰", color: "green" },
  { glyph: "▰", color: "blue" },
  { glyph: "·", color: "grey" },
  { glyph: "▱", color: "yellow" },
] as const;

const STAGES = ["plan", "implement", "check", "check-fix", "mob-review", "ci", "ai-review", "sync-main", "merged"];
const STATES = [undefined, "busy", "idle", "done", "empty", "end", "waiting", "bg"] as const;
const SECTIONS = Object.values(Section);
const SINCE = [undefined, 1_000, 5_000, 59_000, 61_000, 125_000, 700_000, 1_900_000, 3_700_000, 8_000_000, -5_000];

const status = (): unknown[] => {
  const out: unknown[] = [];

  for (let i = 0; i < 1500; i++) {
    const state = pick(STATES);
    const e: Entry = { tab: "ws", section: pick(SECTIONS), glyph: "G", label: "ws", state };
    const age = pick(SINCE);

    if (age !== undefined) e.since = NOW - age;

    if (next(4) === 0) e.actionSince = NOW - pick(SINCE.filter((a): a is number => a !== undefined));
    const cardOf = pick(CARDS);

    if (cardOf) e.card = cardOf;

    if (next(3) === 0) e.progress = { cells: {} as never, current: pick(STAGES) as never, mergeable: next(5) === 0, closed: false, text: "t", bar: [...BAR].slice(0, 1 + next(4)) };

    if (next(3) === 0) e.task = pick(["check fixes · lint", "implement (stack 2/3)", ""]);

    if (next(5) === 0) e.agents = pick([0, 1, 3]);

    if (next(6) === 0) e.proposals = pick([0, 1, 2]);

    if (next(4) === 0) e.tool = pick(["Bash", "Edit", ""]);

    if (next(6) === 0) e.goal = pick(["resolving feedback", "/ship-pr"]);

    if (next(4) === 0) e.action = pick(["Bash", "Edit", ""]);

    if (next(8) === 0) e.tooling = true;

    if (next(10) === 0) e.fault = pick(["bad cache", ""]);

    if (next(10) === 0) e.error = pick(["rm failed", ""]);

    if (next(10) === 0) e.blocked = pick(["merged-unsaved", "other" as never]);

    if (next(10) === 0) e.unsaved = true;

    if (next(8) === 0) e.localReview = pick(["3 findings", "x\x1b[31my"]);

    if (next(8) === 0) e.cleanup = "no PR to ship";

    if (next(8) === 0) e.idleHint = "idle 9d: icebox it";

    if (next(10) === 0) e.priorityStuck = true;

    if (next(10) === 0) e.asleep = true;

    if (next(6) === 0) e.finish = pick(["finished", "stalled"] as const);
    out.push({ entry: e, now: NOW, out: statusFor(e) ?? null });
  }

  return out;
};

const durations = [-5, 0, 999, 1_000, 59_999, 60_000, 61_500, 599_000, 600_000, 719_000, 3_599_000, 3_600_000, 3_900_000, 86_400_000, 90_061_000].flatMap((ms) =>
  [true, false].map((seconds) => ({ ms, seconds, out: durationText(ms, { seconds }) })),
);

const WRAPS = ["", "   ", "hello", "hello world", "one two three four five six", "supercalifragilisticexpialidocious", "ab 🙂🙂🙂 cd", "tab\tsep\nnl  gap", "日本語 text", "x".repeat(30), "a\xa0b c"];
const wraps = WRAPS.flatMap((text) => [1, 2, 5, 8, 10, 24].map((width) => ({ text, width, out: wrapText(text, width) })));

const BADGES = [[], [{ text: "ok" }], [{ text: "ok", color: "green" }, { text: "build 12", color: "red" }], [{ text: "abcdefghijklmnop" }, { text: "zz" }, { text: "yy", color: "blue" }]] as const;
const badged = ["   idle", "   working:check:run 3m", "", "   a very long status text that will not fit"].flatMap((text) =>
  BADGES.flatMap((badges) =>
    [undefined, "▕██░░░▏40%", "!!"].flatMap((edge) =>
      [0, 4, 10, 20, 30, 50].map((inner) => ({ text, badges, edge: edge ?? null, inner, out: badgedRow(text, [...badges], edge, inner) })),
    ),
  ),
);

writeFileSync(new URL("./text.json", import.meta.url), `${JSON.stringify({ status: status(), durations, wraps, badged })}\n`);
