import type { QueueView } from "./check-tickets";
import { checksBadge } from "./checks";
import { localReviewBadge, prListBadge, prPanelBadge, requestsBadge, workBadge } from "./my-badges";
import { LOCAL_REVIEW_TAB } from "./orchestration";
import type { TabBadge } from "./tab-badge";

/** What the badges read besides their own caches. With no `queue`, the @perf card has no badge. */
export interface BadgeSources {
  queue?: QueueView;
}

/** The badge of orchestration tab `tab`. A tab with no list has none; @perf shows the check queue it holds. */
export function readBadge(tab: string, { queue }: BadgeSources = {}): TabBadge | undefined {
  switch (tab) {
    case "@prs":
      return prPanelBadge(prListBadge("prs"), prListBadge("reviews"));
    case "@work":
      return workBadge();
    case "@requests":
      return requestsBadge();
    case LOCAL_REVIEW_TAB:
      return localReviewBadge();
    case "@perf":
      return queue && checksBadge(queue);
    default:
      return undefined;
  }
}
