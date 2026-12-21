/** An item's priority, labels and the items above it. */
export interface ItemFacts {
  /** The provider's priority name; empty when the item has none. */
  priority: string;
  labels: readonly string[];
  /** The ids of the items above it, nearest first: a Jira key, or `owner/repo#n` for a GitHub issue. */
  ancestors: readonly string[];
}
