import { Decision, type CiState } from "./pr-look";
import type { PrRow } from "./pr-rows";
import { isConflicted } from "./pr-stage";

/**
 * Stacked PRs in a PR list: a PR whose base branch is another listed PR's head branch sits on top of it. Each stack
 * shows as one summary row, its bottom PR (the one closest to the default branch) folded over every layer's state;
 * expanded, it shows each layer as itself, bottom first, the layers indented under the bottom one. Pure.
 */

/** Where a drawn row sits in its stack. */
export interface StackMark {
  /** The URL of the stack's bottom PR, which names the stack. */
  key: string;
  /** 0 for the bottom PR, then one more per layer it sits on. */
  depth: number;
  /** Place among the stack's layers, bottom first. */
  position: number;
  /** PRs in the stack. */
  size: number;
  expanded: boolean;
  /** The last of its siblings, so its tree glyph closes the branch. */
  last: boolean;
  /** Every layer's own row, bottom first, while the stack is folded: the bottom one is what keys act on, never the summary. */
  layers?: readonly PrRow[];
}

/** One stack's layers, bottom first, each with how deep it sits and whether it closes its siblings. */
interface PrStack {
  key: string;
  layers: { row: PrRow; depth: number; last: boolean }[];
}

/** A merged PR has left its stack, and a row with no head branch cannot hold one up. */
const stackable = (r: PrRow) => !r.merged && r.branch !== undefined;

/**
 * Every stack of two or more PRs in `rows`, linked within each repo by base branch to head branch. A fork's PR never
 * holds one up, since its head branch lives in another repo, and neither does a head branch two listed PRs share.
 */
export function stacksIn(rows: readonly PrRow[]): PrStack[] {
  const unmerged = rows.filter(stackable);
  const headKey = (r: PrRow, branch: string | undefined) => `${r.repo}\0${branch}`;
  const byHead = Map.groupBy(unmerged.filter((r) => !r.crossRepo), (r) => headKey(r, r.branch));

  const parentOf = (r: PrRow): PrRow | undefined => {
    const heads = r.base === undefined || r.base === r.branch ? undefined : byHead.get(headKey(r, r.base));

    return heads?.length === 1 ? heads[0] : undefined;
  };

  const childrenOf = Map.groupBy(unmerged.filter((r) => parentOf(r) !== undefined), (r) => parentOf(r)!.url);

  const walk = (row: PrRow, depth: number, last: boolean, seen: ReadonlySet<string>): PrStack["layers"] => {
    const children = (childrenOf.get(row.url) ?? []).filter((c) => !seen.has(c.url)).toSorted((a, b) => a.number - b.number);
    const next = new Set([...seen, row.url]);

    return [{ row, depth, last }, ...children.flatMap((c, i) => walk(c, depth + 1, i === children.length - 1, next))];
  };

  return unmerged.flatMap((r) => (parentOf(r) === undefined && childrenOf.has(r.url) ? [{ key: r.url, layers: walk(r, 0, true, new Set()) }] : []));
}

const CI_RANK: Record<CiState, number> = { failure: 0, pending: 1, success: 2, none: 3 };

/**
 * The bottom PR with every layer's trouble folded in: the worst CI, a conflict or a change request in any layer, the
 * threads and failed checks of all of them, and the newest update. Merge state and review decision otherwise stay the
 * bottom PR's, since a layer above is always blocked on the one below.
 */
export function summaryOf(layers: readonly PrRow[]): PrRow {
  const [bottom, ...rest] = layers;

  if (!bottom) {
    throw new Error("summaryOf needs at least one PR: it was given an empty stack");
  }

  if (rest.length === 0) {
    return bottom;
  }

  const ci = layers.flatMap((l) => (l.ci ? [l.ci] : [])).toSorted((a, b) => CI_RANK[a] - CI_RANK[b])[0];
  const total = (field: "humanThreads" | "botThreads") => layers.reduce((n, l) => n + (l[field] ?? 0), 0);
  const failing = [...new Set(layers.flatMap((l) => l.failing ?? []))].toSorted();
  const updatedAt = layers.map((l) => l.updatedAt).toSorted((a, b) => Date.parse(b) - Date.parse(a))[0] ?? bottom.updatedAt;
  const humanThreads = total("humanThreads");
  const botThreads = total("botThreads");
  const out: PrRow = { ...bottom, updatedAt };

  if (ci) {
    out.ci = ci;
  }

  if (layers.some(isConflicted)) {
    out.mergeable = "CONFLICTING";
  }

  if (layers.some((l) => l.decision === Decision.ChangesRequested)) {
    out.decision = Decision.ChangesRequested;
  }

  if (humanThreads) {
    out.humanThreads = humanThreads;
  }

  if (botThreads) {
    out.botThreads = botThreads;
  }

  if (failing.length) {
    out.failing = failing;
  }

  if (layers.some((l) => l.reviewRequested)) {
    out.reviewRequested = true;
  }

  return out;
}

/**
 * The rows to draw: each stack folded into its summary row, or, when its key is in `expanded`, its layers as themselves.
 * A stack takes the place of its first PR in `rows`, so a list sorted by update or status puts it where its liveliest
 * layer would go; every other row keeps its place.
 */
export function foldStacks(rows: readonly PrRow[], expanded: ReadonlySet<string>): PrRow[] {
  const stacks = stacksIn(rows);
  const stackByUrl = new Map(stacks.flatMap((s) => s.layers.map((l) => [l.row.url, s] as const)));
  const firstAt = new Map(rows.map((r, i) => [stackByUrl.get(r.url), i] as const).toReversed());

  const drawn = (s: PrStack): PrRow[] => {
    const size = s.layers.length;
    const isExpanded = expanded.has(s.key);
    const mark = (position: number): StackMark => ({ key: s.key, depth: s.layers[position]!.depth, position, size, expanded: isExpanded, last: s.layers[position]!.last });

    if (!isExpanded) {
      const own = s.layers.map((l) => l.row);

      return [{ ...summaryOf(own), stack: { ...mark(0), layers: own } }];
    }

    return s.layers.map((l, i) => ({ ...l.row, stack: mark(i) }));
  };

  return rows.flatMap((r, i) => {
    const s = stackByUrl.get(r.url);

    if (!s) {
      return [r];
    }

    return firstAt.get(s) === i ? drawn(s) : [];
  });
}

/** Whether a drawn row is a layer above a stack's bottom PR, which follows its bottom PR wherever that goes. */
export const isLayer = (r: PrRow): boolean => (r.stack?.depth ?? 0) > 0;

/** The PR a key acts on: the bottom PR's own row for a folded summary, else the row itself. */
export const ownRow = (r: PrRow): PrRow => r.stack?.layers?.[0] ?? r;

/** Every PR a drawn row stands for, as its own row: all of a folded stack's layers, else the row's own. */
export const ownRows = (r: PrRow): readonly PrRow[] => r.stack?.layers ?? [ownRow(r)];

/** `leads`, ordered by a view, with each expanded stack's layers after its bottom PR, in stack order. */
export function withLayers(leads: readonly PrRow[], all: readonly PrRow[]): PrRow[] {
  const layers = Map.groupBy(all.filter(isLayer), (r) => r.stack!.key);

  return leads.flatMap((r) => (r.stack && !isLayer(r) ? [r, ...(layers.get(r.stack.key) ?? []).toSorted((a, b) => a.stack!.position - b.stack!.position)] : [r]));
}

/** The rows a view orders: every row but the layers above a bottom PR, which `withLayers` puts back. */
export const withoutLayers = (rows: readonly PrRow[]): PrRow[] => rows.filter((r) => !isLayer(r));

/** PRs a drawn row stands for: a folded stack counts all its layers. */
export const prCount = (r: PrRow): number => (r.stack && !r.stack.expanded ? r.stack.size : 1);

/** PRs in `rows`, a folded stack counting all its layers. */
export const prsIn = (rows: readonly PrRow[]): number => rows.reduce((n, r) => n + prCount(r), 0);

/** The title's lead: `▸ 3 ` on a folded stack, `▾ 3 ` on an expanded bottom PR, the tree glyph on a layer above it. */
export function stackPrefix(r: PrRow): string {
  const s = r.stack;

  if (!s) {
    return "";
  }

  if (s.depth === 0) {
    return `${s.expanded ? "▾" : "▸"} ${s.size} `;
  }

  return `${"  ".repeat(s.depth - 1)}${s.last ? "└" : "├"} `;
}

/** The stack key to expand or fold for the drawn row, if it is in a stack. */
export const stackKeyOf = (r: PrRow | undefined): string | undefined => r?.stack?.key;

/** `expanded` with `key` flipped. */
export const toggleStack = (expanded: ReadonlySet<string>, key: string): Set<string> =>
  expanded.has(key) ? new Set([...expanded].filter((k) => k !== key)) : new Set([...expanded, key]);
