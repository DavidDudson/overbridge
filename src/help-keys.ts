import type { BindingPane, Bindings } from "./binding-types";
import { bindingEntries, paneBindings } from "./bindings";
import { Keyset, legendEntries, type LegendEntry } from "./keys";
import { ORCHESTRATION_TABS, orchestrationTab } from "./orchestration";
import { LOCAL_REVIEW_LABELS } from "./local-review-view";
import { ACTION_KEY, WATCH_KEY } from "./pr-stage";
import { ARTIFACTS_KEY, EXPAND_KEY, FOCUS_KEY, FREEZE_KEY, GROUP_KEY, HELP_KEY, KILL_KEY, LAYOUT_KEY, NEW_KEY, NEXT_KEY, PERF_KEY, REVIEW_KEY, SORT_KEY } from "./sidebar-keys";

/** The sidebar help panel's groups: every key comes from a constant or the shared `Keyset`, so help follows a rebind. */

/** One listed key: as printed (`j/k`, `⌥1-9`) and what it does. */
export type HelpEntry = LegendEntry;

export interface HelpGroup {
  title: string;
  entries: HelpEntry[];
}

const entry = (key: string, word: string): HelpEntry => ({ key, word });

/** The sidebar's own keys, grouped by what they act on. */
export const SIDEBAR_GROUPS: readonly HelpGroup[] = [
  { title: "Navigate", entries: [entry("j/k", "next / previous tab"), entry("h/l", "tab history back / forward"), entry("1-9", "go to workspace"), entry("click", "go to tab"), entry(NEXT_KEY, "next tab needing you"), entry(PERF_KEY, "Stats tab")] },
  { title: "Workspace", entries: [entry(NEW_KEY, "new workspace"), entry(FREEZE_KEY, "freeze (icebox)"), entry(REVIEW_KEY, "review proposals"), entry(`${KILL_KEY} ${KILL_KEY}`, "kill, twice to confirm"), entry(EXPAND_KEY === " " ? "␣" : EXPAND_KEY, "expand this card")] },
  { title: "List", entries: [entry(SORT_KEY, "sort order"), entry(FOCUS_KEY, "focus: needs-you only"), entry(LAYOUT_KEY, "compact / wide cards")] },
  { title: "Other", entries: [entry(ARTIFACTS_KEY, "artifacts viewer"), entry(HELP_KEY, "this help"), entry("q", "quit sidebar")] },
];

/** A pane's keys: its shared keyset plus what the pane binds itself. `pane` is the `OrchestrationTab.pane` that shows it. */
interface PaneHelp {
  pane: string;
  title: string;
  entries: HelpEntry[];
}

const prExtras = [...new Map(Object.values(ACTION_KEY).map((a) => [a.key, entry(a.key, a.word)])).values(), entry(WATCH_KEY.toggle, "pause / resume watch"), entry(WATCH_KEY.wake, "wake workspace")];

/** Every pane's keys, in the order the tabs run. */
const PANES: readonly PaneHelp[] = [
  { pane: "worklist", title: "Tickets", entries: legendEntries(Keyset.worklist) },
  { pane: "prs", title: "Pull Requests", entries: [...legendEntries(Keyset.prs), ...prExtras] },
  { pane: "requests", title: "Requests", entries: [...legendEntries(Keyset.requests, { approve: "approve once", delete: "deny" }), entry("w", "approve for workspace")] },
  { pane: "local-review-pane", title: "Local review", entries: legendEntries(Keyset.localReview, LOCAL_REVIEW_LABELS) },
  { pane: "perf", title: "Stats", entries: [...legendEntries(Keyset.perfCommands), entry("t", "filter threshold (commands) / tree (procs)"), entry("w", "window"), entry("b", "group by")] },
  { pane: "explore", title: "Explore", entries: legendEntries(Keyset.explore, { enter: "open" }) },
];

/** The keys of the checks and frozen views, which live inside the Stats and Tickets tabs. */
const SUBVIEWS: readonly PaneHelp[] = [
  { pane: "prs", title: "Pull Requests · reviews table", entries: legendEntries(Keyset.reviews).filter((e) => !legendEntries(Keyset.prs).some((p) => p.key === e.key)) },
  { pane: "perf", title: "Stats · checks", entries: [...legendEntries(Keyset.checksQueue, { delete: "stop check" }), entry("K/J", "move ticket up / down")] },
  { pane: "perf", title: "Stats · calls and check runs", entries: [...legendEntries(Keyset.checksRecent), entry("t", "threshold of the slow / large filter"), entry("w", "window")] },
  { pane: "worklist", title: "Tickets · frozen", entries: legendEntries(Keyset.frozen, { freeze: "thaw", view: "tickets" }) },
];

/** The sidebar's groups, with `GROUP_KEY` in its List group when `groupKey` (a decorator gives groups, so the key does something). */
const sidebarGroups = (groupKey: boolean): readonly HelpGroup[] =>
  groupKey ? SIDEBAR_GROUPS.map((g) => (g.title === "List" ? { ...g, entries: [...g.entries, entry(GROUP_KEY, "group by decorator / lanes")] } : g)) : SIDEBAR_GROUPS;

/** The binding pane behind each pane's main help group; sub-views list none of their own. */
const BOUND_PANE = new Map<string, BindingPane>([
  ["worklist", "tickets"],
  ["prs", "prs"],
]);

/**
 * The groups to list for the tab `tab`: an orchestration tab's own pane first (with its sub-views), then the sidebar's keys,
 * then the other panes; a workspace tab has no pane, so the sidebar's keys lead. The root config's `bindings` follow the
 * keys of their pane, and the sidebar's get a group of their own. `groupKey` lists the decorator group key. `fault` is why a
 * `bindings` block would not load (`BindingSource.fault`): it heads the bindings group, so a key that does nothing says why.
 */
export function helpGroups(tab?: string, bindings?: Bindings, { groupKey = false, fault }: { groupKey?: boolean; fault?: string } = {}): HelpGroup[] {
  const pane = tab === undefined ? undefined : orchestrationTab(tab)?.pane;
  const known = new Set(ORCHESTRATION_TABS.flatMap((t) => (t.pane ? [t.pane] : [])));

  const bound = (p: PaneHelp): PaneHelp => {
    const target = BOUND_PANE.get(p.pane);

    return target === undefined ? p : { ...p, entries: [...p.entries, ...bindingEntries(paneBindings(bindings, target))] };
  };

  const all = [...PANES.map(bound), ...SUBVIEWS].filter((p) => known.has(p.pane));
  const mine = all.filter((p) => p.pane === pane);
  const rest = all.filter((p) => p.pane !== pane);

  const sidebarBound = [...(fault ? [entry("!", fault)] : []), ...bindingEntries(paneBindings(bindings, "sidebar"))];
  const sidebar = sidebarBound.length ? [...sidebarGroups(groupKey), { title: "Bindings", entries: sidebarBound }] : sidebarGroups(groupKey);

  return [...mine, ...sidebar, ...rest].map(({ title, entries }) => ({ title, entries }));
}
