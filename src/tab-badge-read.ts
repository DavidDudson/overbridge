import { localReviewBadge, prListBadge, prPanelBadge, requestsBadge, workBadge } from "./my-badges";
import { LOCAL_REVIEW_TAB } from "./orchestration";
import type { TabBadge } from "./tab-badge";

/** The badge of orchestration tab `tab`. A tab with no list has none. */
export function readBadge(tab: string): TabBadge | undefined {
  switch (tab) {
    case "@prs":
      return prPanelBadge(prListBadge("prs"), prListBadge("reviews"));
    case "@work":
      return workBadge();
    case "@requests":
      return requestsBadge();
    case LOCAL_REVIEW_TAB:
      return localReviewBadge();
    default:
      return undefined;
  }
}
