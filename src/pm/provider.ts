
/** An item's priority, labels and the items above it. */
export interface ItemFacts {
  /** The provider's priority name; empty when the item has none. */
  priority: string;
  labels: readonly string[];
  /** The ids of the items above it, nearest first: a Jira key, or `owner/repo#n` for a GitHub issue. */
  ancestors: readonly string[];
}

/** Whether an item still needs work. */
const ItemStatus = { Open: "open", Done: "done" } as const;

type ItemStatus = (typeof ItemStatus)[keyof typeof ItemStatus];

/**
 * A project-management backend. Everything else in overbridge talks to this
 * interface and never branches on the provider name. Calls are synchronous like
 * the rest of the CLI; `title` hits the network, so renderers use `cachedTitle`.
 */
/**
 * The `{type}` for a branch: the `branch-types` entry for the first of `types` that has one (an exact
 * match, then ignoring case), else `branch-types.default`, else `feat`.
 */
/**
 * Branch and workspace names from the config's templates, falling back to the provider's defaults.
 * `normalize` turns a user-typed id into the provider's form (`42` → `ENG-42`); `number` is its digits.
 */