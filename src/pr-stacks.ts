import type { CiState } from "./pr-look";
import type { PrRow } from "./pr-rows";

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
  /** The last layer drawn, so its tree glyph closes the branch. */
  last: boolean;
  /** The bottom PR's own row while the stack is folded: the row actions act on, never the summary. */
  own?: PrRow;
}

/** The layers of one stack, bottom first, each with how deep it sits. */
interface StackOf {
  key: string;
  layers: { row: PrRow; depth: number }[];
}

/** A merged PR has left the stack, and a row with no head branch cannot hold one up. */
const stackable = (r: PrRow) => !r.merged && r.branch !== undefined;

/** Every stack of two or more PRs in `rows`, linked within each repo by base branch to head branch. */
export function stacksIn(rows: readonly PrRow[]): StackOf[] {
  const open = rows.filter(stackable);
  const headOf = new Map(open.map((r) => [`${r.repo}\0${r.branch}`, r] as const));
  const parentOf = (r: PrRow) => (r.base === undefined || r.base === r.branch ? undefined : headOf.get(`${r.repo}\0${r.base}`));
  const childrenOf = Map.groupBy(open.filter((r) => parentOf(r) !== undefined), (r) => parentOf(r)!.url);

  const walk = (row: PrRow, depth: number, seen: ReadonlySet<string>): StackOf["layers"] => {
    const children = (childrenOf.get(row.url) ?? []).filter((c) => !seen.has(c.url)).toSorted((a, b) => a.number - b.number);
    const next = new Set([...seen, row.url]);

    return [{ row, depth }, ...children.flatMap((c) => walk(c, depth + 1, next))];
  };

  return open.flatMap((r) => (parentOf(r) === undefined && childrenOf.has(r.url) ? [{ key: r.url, layers: walk(r, 0, new Set()) }] : []));
}

const CI_RANK: Record<CiState, number> = { failure: 0, pending: 1, success: 2, none: 3 };

const CONFLICTING = "CONFLICTING";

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

  if (rest.length === 0) return bottom;
  const ci = layers.flatMap((l) => (l.ci ? [l.ci] : [])).toSorted((a, b) => CI_RANK[a] - CI_RANK[b])[0];
  const total = (field: "humanThreads" | "botThreads") => layers.reduce((n, l) => n + (l[field] ?? 0), 0);
  const failing = [...new Set(layers.flatMap((l) => l.failing ?? []))].toSorted();
  const updatedAt = layers.map((l) => l.updatedAt).toSorted((a, b) => Date.parse(b) - Date.parse(a))[0] ?? bottom.updatedAt;
  const conflict = layers.some((l) => l.mergeable === CONFLICTING || l.mergeState === "DIRTY");
  const changes = layers.some((l) => l.decision === "CHANGES_REQUESTED");
  const humanThreads = total("humanThreads");
  const botThreads = total("botThreads");
  const out: PrRow = { ...bottom, updatedAt };

  if (ci) out.ci = ci;

  if (conflict) out.mergeable = CONFLICTING;

  if (changes) out.decision = "CHANGES_REQUESTED";

  if (humanThreads) out.humanThreads = humanThreads;

  if (botThreads) out.botThreads = botThreads;

  if (failing.length) out.failing = failing;

  if (layers.some((l) => l.reviewRequested)) out.reviewRequested = true;

  return out;
}

/**
 * The rows to draw: each stack folded into its summary row, or, when its key is in `expanded`, its layers as themselves.
 * A stack takes the place of its first PR in `rows`, so a list sorted by update or status puts it where its liveliest
 * layer would go; every other row keeps its place.
 */
export function foldStacks(rows: readonly PrRow[], expanded: ReadonlySet<string>): PrRow[] {
  const stacks = stacksIn(rows);
  const stackOf = new Map(stacks.flatMap((s) => s.layers.map((l) => [l.row.url, s] as const)));

  const drawn = (s: StackOf): PrRow[] => {
    const size = s.layers.length;
    const open = expanded.has(s.key);
    const mark = (position: number, depth: number): StackMark => ({ key: s.key, depth, position, size, expanded: open, last: position === size - 1 });

    if (!open) {
      const bottom = s.layers[0]!.row;

      return [{ ...summaryOf(s.layers.map((l) => l.row)), stack: { ...mark(0, 0), own: bottom } }];
    }

    return s.layers.map((l, i) => ({ ...l.row, stack: mark(i, l.depth) }));
  };

  return rows.flatMap((r, i) => {
    const s = stackOf.get(r.url);

    if (!s) return [r];
    const first = rows.findIndex((x) => stackOf.get(x.url) === s);

    return first === i ? drawn(s) : [];
  });
}

/** Whether a drawn row is a layer above a stack's bottom PR, which follows its bottom PR wherever that goes. */
export const isLayer = (r: PrRow): boolean => (r.stack?.depth ?? 0) > 0;

/** The PR a key acts on: the bottom PR's own row for a folded summary, else the row itself. */
export const ownRow = (r: PrRow): PrRow => r.stack?.own ?? r;

/** `tops`, ordered by a view, with each expanded stack's layers after its bottom PR, in stack order. */
export function withLayers(tops: readonly PrRow[], all: readonly PrRow[]): PrRow[] {
  const layers = Map.groupBy(all.filter(isLayer), (r) => r.stack!.key);

  return tops.flatMap((r) => (r.stack && !isLayer(r) ? [r, ...(layers.get(r.stack.key) ?? []).toSorted((a, b) => a.stack!.position - b.stack!.position)] : [r]));
}

/** The rows a view orders: every row but the layers, which `withLayers` puts back. */
export const topsOf = (rows: readonly PrRow[]): PrRow[] => rows.filter((r) => !isLayer(r));

/** PRs a drawn row stands for: a folded stack counts all its layers. */
export const prCount = (r: PrRow): number => (r.stack && !r.stack.expanded ? r.stack.size : 1);

/** The title's lead: `▸ 3 ` on a folded stack, `▾ 3 ` on an expanded bottom PR, the tree glyph on a layer above it. */
export function stackPrefix(r: PrRow): string {
  const s = r.stack;

  if (!s) return "";

  if (s.depth === 0) return `${s.expanded ? "▾" : "▸"} ${s.size} `;

  return `${"  ".repeat(s.depth - 1)}${s.last ? "└" : "├"} `;
}

/** The stack key to expand or fold for the drawn row, if it is in a stack. */
export const stackKeyOf = (r: PrRow | undefined): string | undefined => r?.stack?.key;

/** `expanded` with `key` flipped. */
export const toggleStack = (expanded: ReadonlySet<string>, key: string): Set<string> =>
  expanded.has(key) ? new Set([...expanded].filter((k) => k !== key)) : new Set([...expanded, key]);
