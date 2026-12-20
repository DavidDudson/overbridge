// Records tests/golden/views.json from the TypeScript sidebar's view cycling: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-views.ts`.
import { writeFileSync } from "node:fs";
import { groupOrder, nextGrouping, nextSidebarSort, offeredGrouping, offeredSort, type SidebarSort } from "../../../../src/decorators";
import { SIDEBAR_LAYOUTS } from "../../../../src/config";
import { isCompact, toggledLayout } from "../../../../src/sidebar-card";
import { type Entry, Section, sortEntries } from "../../../../src/sidebar";

const MODES: SidebarSort[] = ["alpha", "status", "age", "decor:a", "decor:b", "decor:gone"];
const IDS = [[], ["a"], ["a", "b"], ["b", "a"]];
const CURRENT = [undefined, "a", "b", "gone"];

const nextSorts = MODES.flatMap((mode) => IDS.map((ids) => ({ mode, ids, out: nextSidebarSort(mode, ids) })));
const offeredSorts = MODES.flatMap((mode) => IDS.map((configured) => ({ mode, configured, out: offeredSort(mode, configured) })));
const nextGroupings = CURRENT.flatMap((current) => IDS.map((ids) => ({ current: current ?? null, ids, out: nextGrouping(current, ids) ?? null })));
const offeredGroupings = CURRENT.flatMap((current) => IDS.map((configured) => ({ current: current ?? null, configured, out: offeredGrouping(current, configured) ?? null })));
const layouts = SIDEBAR_LAYOUTS.flatMap((setting) => [1, 35, 36, 37, 80].map((width) => ({ setting, width, compact: isCompact(setting, width), toggled: toggledLayout(setting, width) })));

const ORDERS = [
  { listed: [], named: [] },
  { listed: ["Team B", "Team A"], named: ["Team A", "Team C", "other", "Team B"] },
  { listed: ["x", "x", ""], named: ["z", "y10", "y9", "other", "x"] },
  { listed: ["a\x1b[31mb", "other"], named: ["c", "a\x1b[31mb"] },
  { listed: ["abcdefghijklmnopqrstuvwxyz0123456789"], named: ["abcdefghijklmnopqrstuvwx", "m"] },
];
const orders = ORDERS.map((c) => ({ ...c, out: groupOrder(c.listed, c.named) }));

const entry = (tab: string, section: Section, extra: Partial<Entry> = {}): Entry => ({ tab, section, glyph: "", label: tab, ...extra });
const decor = (team: string | undefined, rank: number) => ({ sort: { rank }, group: (team === undefined ? {} : { team }) as Record<string, string>, badges: [] });
const LIST: Entry[] = [
  entry("@root", Section.Orchestration),
  entry("w-1", Section.Workspaces, { state: "busy", since: 30, decor: decor("Team B", 3) }),
  entry("w-2", Section.Workspaces, { state: "waiting", since: 20, decor: decor("Team A", 2) }),
  entry("w-3", Section.Workspaces, { state: "idle", decor: decor(undefined, 1) }),
  entry("w-10", Section.Workspaces, { state: "busy", since: 10, decor: decor("Team A", 9) }),
  entry("w-4", Section.Workspaces, { state: "done", since: 5, decor: decor("Team C", 4) }),
  entry("w-5", Section.Watching, { state: "idle" }),
  entry("w-6", Section.Workspaces, { state: "idle", decor: decor("other", 5) }),
];
const GROUPINGS = [{ id: "team", listed: [] }, { id: "team", listed: ["Team C", "Team B"] }, { id: "none", listed: ["Team A"] }];
const grouped = (["alpha", "status", "age", "decor:rank"] as SidebarSort[]).flatMap((mode) =>
  GROUPINGS.map((grouping) => ({ mode, grouping, out: sortEntries(LIST, mode, grouping).map((e) => ({ tab: e.tab, group: (e as { group?: string }).group ?? null })) })),
);

writeFileSync(new URL("./views.json", import.meta.url), `${JSON.stringify({ list: LIST, nextSorts, offeredSorts, nextGroupings, offeredGroupings, layouts, orders, grouped })}\n`);
