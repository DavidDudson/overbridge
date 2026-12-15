import type { PmName, ProjectManagement } from "../project-config";
import type { RunResult } from "../util";

/** An issue/ticket as a provider reports it. */
export interface WorkItem {
  id: string;
  title: string;
  url: string;
}

/** One level of an item's hierarchy, such as an Initiative, Epic, Task or Subtask. */
export interface ItemNode {
  id: string;
  title: string;
  /** The provider's own status name, such as Jira's `In Progress` or GitHub's `open`. Empty when unknown. */
  status: string;
  url: string;
}

/** An item's priority, labels and the items above it. */
export interface ItemFacts {
  /** The provider's priority name; empty when the item has none. */
  priority: string;
  labels: readonly string[];
  /** The ids of the items above it, nearest first: a Jira key, or `owner/repo#n` for a GitHub issue. */
  ancestors: readonly string[];
}

/** Whether an item still needs work. */
export const ItemStatus = { Open: "open", Done: "done" } as const;

export type ItemStatus = (typeof ItemStatus)[keyof typeof ItemStatus];

/** What `createItem` needs to file a new item. */
export interface NewItem {
  title: string;
  body: string;
  labels?: string[];
  /** Id of a parent item (an epic). */
  parent?: string;
}

/**
 * A project-management backend. Everything else in overbridge talks to this
 * interface and never branches on the provider name. Calls are synchronous like
 * the rest of the CLI; `title` hits the network, so renderers use `cachedTitle`.
 */
export interface Provider {
  readonly name: PmName;
  /** The item id a branch name refers to, e.g. `feat/ENG-12-x` or `12-x`. */
  idFromBranch(branch: string): string | undefined;
  /** Web URL for an item. */
  link(id: string): string;
  /** Fetch an item's title from the backend. */
  title(id: string): string | undefined;
  /** Whether the item is finished (a closed issue, a ticket in a Done status); undefined when it can't be read. Hits the network. */
  status(id: string): ItemStatus | undefined;
  /** The item and its parents, top first (Initiative, Epic, Task, Subtask); empty when the item can't be read. Hits the network. */
  lineage(id: string): ItemNode[];
  /** The item's priority, labels and the ids above it; undefined when the item can't be read. Hits the network. */
  facts(id: string): ItemFacts | undefined;
  /** Open items assigned to me. */
  assigned(): WorkItem[];
  /**
   * The item's types, most specific first: a Jira issue type, or a GitHub issue's labels. They pick the
   * `{type}` of a branch name. Hits the network.
   */
  itemTypes(id: string): string[];
  /**
   * A branch name for `item`, from `project-management.branch` or the provider's default. Needs the network
   * only when the template uses `{type}`.
   */
  branchName(item: { id: string; title: string; stamp?: string }): string;
  /** Workspace name for an item in `repo`, from `project-management.workspace` or the provider's default. */
  workspaceName(id: string, repo: string): string;
  /** File a new item and return it. */
  createItem(item: NewItem): WorkItem;
  /** Replace an item's body. */
  updateItemBody(id: string, body: string): void;
  /** The id of the item's parent (an epic), or undefined when it has none or the parent can't be read. Hits the network. */
  parentOf(id: string): string | undefined;
  /** Close the item as done. Closing a finished item is a no-op for the caller to avoid: check `status` first. */
  closeItem(id: string): void;
  /** Comment on an item; false when an identical comment is already there (best effort) and nothing was posted. */
  commentItem(id: string, text: string): boolean;
  /** An item whose body holds `phrase` (open or closed), or undefined. Used to find a gap item already filed. Hits the network. */
  findByBody(phrase: string): WorkItem | undefined;
}

/**
 * File a tech-debt item where `project-management.tech-debt` says: under that parent item, or
 * tagged with the label when the value is `label:<name>`. Unset files it with no parent.
 */
export function createTechDebtItem(provider: Provider, techDebt: string | undefined, item: NewItem): WorkItem {
  if (techDebt?.startsWith("label:")) {
    const label = techDebt.slice("label:".length).trim();

    return provider.createItem({ ...item, labels: [...(item.labels ?? []), ...(label ? [label] : [])] });
  }

  const filed: NewItem = { ...item };

  if (techDebt) filed.parent = techDebt;

  return provider.createItem(filed);
}

/** Whether a one-line comment is already a line of an existing comments listing. A multi-line text never matches, so it always posts. */
export function hasCommentLine(listing: string, text: string): boolean {
  const wanted = text.trim();

  return !wanted.includes("\n") && listing.split(/\r?\n/).some((line) => line.trim() === wanted);
}

/** A runner a provider may send its `gh` reads through (a scan that overlaps or caches them); undefined means `run`. */
export type ProviderRunner = (cmd: string[], opts?: { cwd?: string }) => RunResult;

/** Builds a provider for a repo's `project-management` block; `cwd` is a worktree of that repo. */
export type ProviderFactory = (config: ProjectManagement, cwd: string, runner?: ProviderRunner) => Provider;

const SLUG_MAX = 40;

/** Lowercase, hyphen-separated slug of `text`, at most `max` characters, never ending in a hyphen. */
export function slug(text: string, max = SLUG_MAX): string {
  return text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+/, "")
    .slice(0, max)
    .replace(/-+$/, "");
}

/** Fill `{name}` placeholders in a name template. Placeholders are checked when the config is read. */
export function renderTemplate(template: string, vars: Record<string, string>): string {
  return template.replace(/\{([a-z]+)\}/g, (whole, name: string) => vars[name] ?? whole);
}

/**
 * The `{type}` for a branch: the `branch-types` entry for the first of `types` that has one (an exact
 * match, then ignoring case), else `branch-types.default`, else `feat`.
 */
export function branchType(types: string[], map: Record<string, string> = {}): string {
  const lower = new Map(Object.entries(map).map(([k, v]) => [k.toLowerCase(), v]));

  for (const type of types) {
    const found = map[type] ?? lower.get(type.toLowerCase());

    if (found) return found;
  }

  return map.default ?? "feat";
}

/**
 * Branch and workspace names from the config's templates, falling back to the provider's defaults.
 * `normalize` turns a user-typed id into the provider's form (`42` → `ENG-42`); `number` is its digits.
 */
export function namer(
  config: ProjectManagement,
  defaults: { branch: string; workspace: string },
  normalize: (id: string) => string,
  itemTypes: (id: string) => string[],
) {
  const number = (id: string) => /(\d+)\s*$/.exec(id)?.[1] ?? id;

  return {
    branchName(item: { id: string; title: string; stamp?: string }) {
      const template = config.branch ?? defaults.branch;
      const id = normalize(item.id);
      const type = template.includes("{type}") ? branchType(itemTypes(id), config.branchTypes) : "";

      const name = renderTemplate(template, { id, number: number(id), slug: slug(item.title, item.stamp ? SLUG_MAX - item.stamp.length - 1 : SLUG_MAX), type });

      return item.stamp ? `${name}-${item.stamp}` : name;
    },
    workspaceName(id: string, repo: string) {
      const normalized = normalize(id);

      return renderTemplate(config.workspace ?? defaults.workspace, { id: normalized, number: number(normalized), repo });
    },
  };
}
