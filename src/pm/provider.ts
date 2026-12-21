/** An item's priority, labels and the items above it. */
export interface ItemFacts {
  /** The provider's priority name; empty when the item has none. */
  priority: string;
  labels: readonly string[];
  /** The ids of the items above it, nearest first: a Jira key, or `owner/repo#n` for a GitHub issue. */
  ancestors: readonly string[];
}

/**
 * A project-management backend. Everything else in overbridge talks to this
 * interface and never branches on the provider name. Calls are synchronous like
 * the rest of the CLI; `title` hits the network, so renderers use `cachedTitle`.
 */
/**
 * The `{type}` for a branch: the `branch-types` entry for the first of `types` that has one (an exact
 * match, then ignoring case), else `branch-types.default`, else `feat`.
 */
