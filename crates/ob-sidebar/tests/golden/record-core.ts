// Records tests/golden/core.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-core.ts`.
import { writeFileSync } from "node:fs";
import { arrangeEntries, bodyRowsFor, clampScroll, type Entry, laneOf, pinnedRowsFor, scrollFor, Section, sortEntries, wantsYou } from "../../../../src/sidebar";
import type { SidebarSort } from "../../../../src/decorators";
import type { StateCard } from "../../../../src/state-card";

const card = (key: string, kind: string): StateCard => ({ headline: { key, class: kind, glyph: "g", color: "grey", text: key }, chips: [], pending: [] });

const entry = (tab: string, section: Section, extra: Partial<Entry> = {}): Entry => ({ tab, section, glyph: "", label: tab, ...extra });

const CARDS = [
  undefined,
  card("pending.plan", "pending"),
  card("failure.ci", "failure"),
  card("run.check", "running"),
  card("wait.check", "waiting"),
  card("run.turn", "running"),
  card("wait.review", "waiting"),
  card("rest.watching", "rest"),
  card("rest.merged", "rest"),
  card("rest.idle", "rest"),
];

const lanes: unknown[] = [];

for (const section of Object.values(Section)) {
  for (const state of [undefined, "busy", "idle", "done", "empty", "end", "waiting"] as const) {
    for (const finish of [undefined, "finished", "stalled"] as const) {
      for (const cardOf of CARDS) lanes.push({ entry: entry("ws", section, { state, finish, card: cardOf }) });
    }
  }
}

for (const extra of [{ fault: "bad" }, { fault: "" }, { error: "x" }, { error: "" }, { blocked: "merged-unsaved" }, { unsaved: true }, { unsaved: false }] as Partial<Entry>[]) {
  for (const section of Object.values(Section)) lanes.push({ entry: entry("ws", section, { state: "idle", card: card("run.check", "running"), ...extra }) });
}

const laneRecords = lanes.map((c) => {
  const e = (c as { entry: Entry }).entry;

  return { entry: e, lane: laneOf(e) ?? null, wants: wantsYou(e) };
});

const LIST: Entry[] = [
  entry("@root", Section.Orchestration),
  entry("@prs", Section.Orchestration),
  entry("ws-10", Section.Workspaces, { state: "busy", since: 300, card: card("run.turn", "running"), decor: { sort: { rank: 2 }, group: {}, badges: [] } }),
  entry("ws-2", Section.Workspaces, { state: "busy", since: 100, card: card("run.turn", "running"), decor: { sort: { rank: 1 }, group: {}, badges: [] } }),
  entry("ws-1", Section.Workspaces, { state: "waiting", since: 200, card: card("pending.plan", "pending") }),
  entry("alpha", Section.Workspaces, { state: "idle", card: card("rest.idle", "rest"), decor: { sort: { rank: 1 }, group: {}, badges: [] } }),
  entry("Beta", Section.Workspaces, { state: "done", since: 50, finish: "stalled", card: card("rest.idle", "rest") }),
  entry("gamma", Section.Workspaces, { state: "idle", fault: "unreadable" }),
  entry("delta", Section.Workspaces, { state: "busy", since: 10, card: card("run.check", "running") }),
  entry("eps", Section.Workspaces, { state: "busy", since: 10, card: card("wait.check", "waiting") }),
  entry("zeta-3", Section.Watching, { state: "busy", since: 400, card: card("run.turn", "running") }),
  entry("zeta-03", Section.Watching, { state: "idle", card: card("rest.watching", "rest") }),
  entry("lr-1", Section.LocalReview, { state: "idle", card: card("rest.idle", "rest") }),
  entry("review-a-1", Section.Reviews, { state: "idle" }),
  entry("my_ws.2", Section.Workspaces, { state: "end", since: 20, unsaved: true }),
  entry("my_ws.10", Section.Workspaces, { state: "busy", since: 5, error: "removal failed" }),
];

const MODES: SidebarSort[] = ["alpha", "status", "age", "decor:rank", "decor:none"];
const sorts = MODES.map((mode) => ({ mode, order: sortEntries(LIST, mode).map((e) => e.tab) }));

const arranged = MODES.flatMap((mode) =>
  [false, true].flatMap((focused) =>
    [undefined, "delta", "zeta-3"].map((keep) => {
      const r = arrangeEntries(LIST, mode, focused, keep);

      return { mode, focused, keep: keep ?? null, order: r.list.map((e) => e.tab), hidden: r.hidden };
    }),
  ),
);

const HEIGHTS = [[], [3], [2, 2, 2, 2, 2], [1, 3, 2, 5, 1, 1, 4], [4, 4, 4]];
const scroll: unknown[] = [];

for (const heights of HEIGHTS) {
  for (const rows of [1, 3, 5, 8, 20]) {
    for (const offset of [0, 1, 3, 9]) {
      scroll.push({ kind: "clamp", heights, rows, offset, out: clampScroll(offset, heights, rows) });

      for (const selected of heights.keys()) scroll.push({ kind: "scroll", heights, rows, offset, selected, out: scrollFor(selected, offset, heights, rows) });
    }
  }
}

const rowsFor = [0, 1, 5, 10, 40].flatMap((height) => [0, 4].flatMap((pinned) => [0, 1].flatMap((footer) => [0, 6].map((help) => ({ height, pinned, footer, help, out: bodyRowsFor(height, pinned, footer, help) })))));
const pinnedRows = [[[], 0], [[3, 2, 1], 0], [[3, 2, 1], 2], [[3, 2, 1], 3]].map(([heights, pinned]) => ({ heights, pinned, out: pinnedRowsFor(heights as number[], pinned as number) }));

writeFileSync(new URL("./core.json", import.meta.url), `${JSON.stringify({ lanes: laneRecords, list: LIST, sorts, arranged, scroll, rowsFor, pinnedRows })}\n`);
