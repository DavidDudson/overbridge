// Records tests/golden/frame.json from the TypeScript sidebar: run it from the repo root with `TZ=Etc/GMT-5 bun run crates/ob-sidebar/tests/golden/record-frame.ts` (the weekly limit counts working hours in the local zone, five hours east of UTC).
import { writeFileSync } from "node:fs";
import { borderLabel, helpLines, panelRows, renderHelp, scrollHelp } from "../../../../src/help-panel";
import { finishedRows, footerRows, renderSidebar, workspacesTitle } from "../../../../src/sidebar";
import type { WorkingHours } from "../../../../src/working-hours";
import { entry, next, NOW, pick } from "./record-entries";

if (new Date(0).getTimezoneOffset() !== -300) throw new Error("run with TZ=Etc/GMT-5");

const secs = NOW / 1000;
const HOURS: WorkingHours = { days: ["mon", "tue", "wed", "thu", "fri"], startMin: 540, endMin: 1020, breaks: [{ startMin: 720, endMin: 780 }] };
const limit = (pct: number, resetsIn: number) => ({ pct, resetsAt: secs + resetsIn });
const LIMITS = [undefined, { at: NOW }, { at: NOW, fiveHour: limit(42, 3_700), weekly: limit(62, 200_000) }, { at: NOW, fiveHour: limit(95, 600), weekly: limit(30, 400_000) }] as const;

const FOOTERS = [
  { kind: "idle" },
  { kind: "prompt", prompt: { text: "" } },
  { kind: "prompt", prompt: { text: "ENG-12 and a long enough text to overflow a narrow pane" } },
  { kind: "prompt", prompt: { text: "x", id: "ENG-12" } },
  { kind: "prompt", prompt: { text: "y", binding: "g", label: "branch" } },
  { kind: "prompt", prompt: { text: "z", binding: "g" } },
  { kind: "busy", id: "ENG-7" },
  { kind: "busy", id: "ENG-7", verb: "freezing" },
  { kind: "busy", id: "ENG-7", verb: "running" },
  { kind: "error", message: "something went wrong while starting the workspace" },
  { kind: "note", message: "note: done" },
] as const;

const SORTS = [undefined, "alpha", "status", "age", "decor:rank"] as const;
const STAGES = [undefined, "plan", "check", "ci", "human-review", "merged", "nonsense"] as const;
const CAUSES = ["cleanup", "merged", "session-ended", "kill", "watching", "paused"] as const;
const finishedRecord = () => ({ ws: pick(["ws1", "a-much-longer-workspace-name"]), label: pick(["", "#12 fix the build", "x\x1b[31my"]), atMs: NOW - pick([0, 5_000, 125_000, 3_700_000, -4_000]), outcome: "removed", cause: pick(CAUSES), ...(next(2) ? { stage: pick(STAGES) } : {}), ...(next(3) === 0 ? { pr: pick(["open", "merged"]) } : {}) });

const frames = Array.from({ length: 160 }, () => {
  const list = Array.from({ length: next(7) }, entry).sort((a, b) => Number(b.section === "orchestration") - Number(a.section === "orchestration"));
  const current = next(list.length + 2) - 1;
  const view = next(3) === 0 ? { compact: true } : next(4) === 0 && list[0] ? { expanded: { tab: list[0].tab, toolCalls: [], now: NOW } } : {};
  const sort = pick(SORTS);
  const grouping = next(3) === 0 ? "rank" : undefined;
  const hidden = next(3) === 0 ? next(5) : undefined;
  const help = next(3) === 0 ? renderHelp(helpLines([{ title: "Nav", entries: [{ key: "j/k", word: "next" }] }], 30), 0, 3, 30) : [];
  const finished = Array.from({ length: next(4) }, finishedRecord);
  const footer = pick(FOOTERS);
  const limits = pick(LIMITS);
  const useHours = next(2) === 0;
  const height = 4 + next(40);
  const width = 12 + next(50);
  const offset = next(3);
  const version = pick(["", "v1.2.3"]);
  const rows = renderSidebar(list, current, { offset, height, width, limits, now: NOW, version, footer: footer as never, view: { ...view, ...(sort ? { sort } : {}), ...(grouping ? { grouping } : {}), ...(hidden === undefined ? {} : { hidden }) } as never, help, workingHours: useHours ? HOURS : undefined, finished: finished as never });

  return { list, current, offset, height, width, limits: limits ?? null, version, footer, view, sort: sort ?? null, grouping: grouping ?? null, hidden: hidden ?? null, help, hours: useHours ? HOURS : null, finished, rows };
});

const GROUPS = [
  { title: "Navigate", entries: [{ key: "j/k", word: "next / previous tab" }, { key: "h/l", word: "tab history back / forward" }, { key: "1-9", word: "go to workspace" }, { key: "click", word: "go to tab" }] },
  { title: "Empty", entries: [] },
  { title: "Other", entries: [{ key: "?", word: "this help" }, { key: "q", word: "quit sidebar" }] },
];
const helps = [0, 10, 24, 39, 40, 41, 60].flatMap((inner) => {
  const lines = helpLines(GROUPS, inner);

  return [0, 1, 5, 12, 40].flatMap((height) =>
    [false, true].flatMap((open) => {
      const rows = panelRows(open, height, lines.length);

      return [0, 2, 99].map((offset) => ({ inner, height, open, offset, lines, rows, scrolled: scrollHelp(offset, 1, lines.length, rows), rendered: renderHelp(lines, offset, rows, inner + 4) }));
    }),
  );
});
const titles = [[], [entry()], [entry(), entry(), entry()]].flatMap((list) => SORTS.flatMap((sort) => [undefined, 0, 3].flatMap((hidden) => ["rank", undefined].map((grouping) => ({ list, sort: sort ?? null, hidden: hidden ?? null, grouping: grouping ?? null, out: workspacesTitle(list, sort as never, hidden, grouping) })))));
const labels = ["", "v1"].map((version) => ({ version, out: borderLabel(version) }));
const footers = FOOTERS.flatMap((footer) => [1, 10, 24, 60].map((inner) => ({ footer, inner, rows: footerRows(footer as never, inner) })));
const finishedCases = Array.from({ length: 60 }, () => {
  const records = Array.from({ length: next(5) }, finishedRecord);
  const inner = pick([10, 24, 40]);
  const spare = next(8);

  return { records, inner, spare, rows: finishedRows(records as never, inner, NOW, spare) };
});

writeFileSync(new URL("./frame.json", import.meta.url), `${JSON.stringify({ offsetMin: 300, frames, helps, titles, labels, footers, finishedCases })}\n`);
