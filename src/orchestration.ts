import { root } from "./paths";

/**
 * Tabs for work across workspaces, listed above the workspaces in the sidebar. Their names start with
 * `@`, which `NAME_RE` rejects, so they never clash with a workspace's tab, agent state or sidebar file.
 */
export interface OrchestrationTab {
  /** The tmux tab name, also the key for its agent state and sidebar pane. */
  tab: string;
  /** What the sidebar shows. */
  label: string;
  /** Where its Claude runs. */
  dir: () => string;
  /** A pane that replaces Claude: the tab runs `overbridge <pane>` beside its sidebar and has no agent. */
  pane?: string;
}

/** The tab that runs a repo's apps and editor on its default branch (`src/explore.ts`). */
export const EXPLORE_TAB = "@explore";

export const LOCAL_REVIEW_TAB = "@local-review";

/** The orchestrator: the one orchestration tab that runs Claude. */
export const ROOT_TAB = "@root";

export const ORCHESTRATION_TABS: readonly OrchestrationTab[] = [
  { tab: ROOT_TAB, label: "Orchestrator", dir: root },
  { tab: "@work", label: "Tickets", dir: root, pane: "worklist" },
  { tab: "@prs", label: "Pull Requests", dir: root, pane: "prs" },
  { tab: "@requests", label: "Requests", dir: root, pane: "requests" },
  { tab: LOCAL_REVIEW_TAB, label: "Local review", dir: root, pane: "local-review-pane" },
  { tab: "@perf", label: "Stats", dir: root, pane: "perf" },
  { tab: EXPLORE_TAB, label: "Explore", dir: root, pane: "explore" },
];

/** Orchestration tabs that older builds opened and this one closes: the check queue lives in @perf, frozen workspaces in @work, reviews in @prs. */
export const RETIRED_TABS: readonly string[] = ["@checks", "@frozen", "@reviews"];

export const orchestrationTab = (tab: string): OrchestrationTab | undefined => ORCHESTRATION_TABS.find((t) => t.tab === tab);

/** Whether `name` is an orchestration tab, which no removal path may touch. */
export const isOrchestrationTab = (name: string): boolean => orchestrationTab(name) !== undefined;

/** Why `name` can't be removed, for every removal path to report the same way. */
export const orchestrationRemoveMessage = (name: string) =>
  `${name} is an orchestration tab, which always stays open; it can't be removed or cleaned up`;
