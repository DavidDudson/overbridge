import { Keyset, legendEntries, type LegendEntry } from "./keys";
import { ORCHESTRATION_TABS, orchestrationTab } from "./orchestration";
import { ACTION_KEY, WATCH_KEY } from "./pr-stage";
import { ARTIFACTS_KEY, EXPAND_KEY, FOCUS_KEY, FREEZE_KEY, HELP_KEY, KILL_KEY, LAYOUT_KEY, NEW_KEY, NEXT_KEY, PERF_KEY, SORT_KEY } from "./sidebar-keys";

/**
 * What the sidebar's help panel lists: the sidebar's own keys, then each pane's. Pure. Every key comes from a constant
 * (`sidebar-keys.ts`, `ACTION_KEY`, `WATCH_KEY`) or the shared table (`Keyset` through `legendEntries`), so the help
 * moves with the bindings. The few pane keys with no constant (Stats' `w` and `b`, the checks view's `K`/`J`) are written here.
 */

/** One listed key: as printed (`j/k`, `⌥1-9`) and what it does. */
export type HelpEntry = LegendEntry;

export interface HelpGroup {
  title: string;
  entries: HelpEntry[];
}

const e = (key: string, word: string): HelpEntry => ({ key, word });

/** The sidebar's own keys, grouped by what they act on. */
export const SIDEBAR_GROUPS: readonly HelpGroup[] = [
  { title: "Navigate", entries: [e("j/k", "next / previous tab"), e("h/l", "tab history back / forward"), e("1-9", "go to workspace"), e("click", "go to tab"), e(NEXT_KEY, "next tab needing you"), e(PERF_KEY, "Stats tab")] },
  { title: "Workspace", entries: [e(NEW_KEY, "new workspace"), e(FREEZE_KEY, "freeze (icebox)"), e(`${KILL_KEY} ${KILL_KEY}`, "kill, twice to confirm"), e(EXPAND_KEY === " " ? "␣" : EXPAND_KEY, "expand this card")] },
  { title: "List", entries: [e(SORT_KEY, "sort order"), e(FOCUS_KEY, "focus: needs-you only"), e(LAYOUT_KEY, "compact / wide cards")] },
  { title: "Other", entries: [e(ARTIFACTS_KEY, "artifacts viewer"), e(HELP_KEY, "this help"), e("q", "quit sidebar")] },
];

/** A pane's keys: its shared keyset plus what the pane binds itself. `pane` is the `OrchestrationTab.pane` that shows it. */
interface PaneHelp {
  pane: string;
  title: string;
  entries: HelpEntry[];
}

const prExtras = [...new Map(Object.values(ACTION_KEY).map((a) => [a.key, e(a.key, a.word)])).values(), e(WATCH_KEY.toggle, "pause / resume watch"), e(WATCH_KEY.wake, "wake workspace")];

/** Every pane's keys, in the order the tabs run. */
const PANES: readonly PaneHelp[] = [
  { pane: "worklist", title: "Tickets", entries: legendEntries(Keyset.worklist) },
  { pane: "prs", title: "Pull Requests", entries: [...legendEntries(Keyset.prs), ...prExtras] },
  { pane: "reviews", title: "Pull Request Reviews", entries: legendEntries(Keyset.reviews) },
  { pane: "requests", title: "Requests", entries: [...legendEntries(Keyset.requests, { approve: "approve once", delete: "deny" }), e("w", "approve for workspace")] },
  { pane: "perf", title: "Stats", entries: [...legendEntries(Keyset.perfCommands), e("w", "window"), e("b", "group by")] },
  { pane: "explore", title: "Explore", entries: legendEntries(Keyset.explore, { enter: "open" }) },
];

/** The keys of the checks and frozen views, which live inside the Stats and Tickets tabs. */
const SUBVIEWS: readonly PaneHelp[] = [
  { pane: "perf", title: "Stats · checks", entries: [...legendEntries(Keyset.checksQueue, { delete: "stop check" }), e("K/J", "move ticket up / down")] },
  { pane: "worklist", title: "Tickets · frozen", entries: legendEntries(Keyset.frozen, { freeze: "thaw", view: "tickets" }) },
];

/**
 * The groups to list for the tab `tab`: an orchestration tab's own pane first (with its sub-views), then the sidebar's keys,
 * then the other panes; a workspace tab has no pane, so the sidebar's keys lead.
 */
export function helpGroups(tab?: string): HelpGroup[] {
  const pane = tab === undefined ? undefined : orchestrationTab(tab)?.pane;
  const known = new Set(ORCHESTRATION_TABS.flatMap((t) => (t.pane ? [t.pane] : [])));
  const all = [...PANES, ...SUBVIEWS].filter((p) => known.has(p.pane));
  const mine = all.filter((p) => p.pane === pane);
  const rest = all.filter((p) => p.pane !== pane);

  return [...mine, ...SIDEBAR_GROUPS, ...rest].map(({ title, entries }) => ({ title, entries }));
}
