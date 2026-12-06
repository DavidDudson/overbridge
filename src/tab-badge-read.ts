import type { QueueView } from "./check-queue";
import { checksBadge } from "./checks";
import { prListBadge, requestsBadge, workBadge } from "./my-badges";
import type { TabBadge } from "./tab-badge";

/** What the badges read besides their own caches. With no `queue`, the @perf card has no badge. */
export interface BadgeSources {
  queue?: QueueView;
}

/** The badge of orchestration tab `tab`. A tab with no list has none; @perf shows the check queue it holds. */
export function readBadge(tab: string, { queue }: BadgeSources = {}): TabBadge | undefined {
  switch (tab) {
    case "@reviews":
      return prListBadge("reviews");
    case "@prs":
      return prListBadge("prs");
    case "@work":
      return workBadge();
    case "@requests":
      return requestsBadge();
    case "@perf":
      return queue && checksBadge(queue);
    default:
      return undefined;
  }
}
