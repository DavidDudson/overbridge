/**
 * Work list model for the project management panel (spike #108).
 * Pure: the same rows always give the same order. No clock, no randomness, no model.
 */

export type WorkStatus = "todo" | "in-progress" | "blocked" | "done";

export interface WorkRow {
  /** The repo the row came from, or the Jira project key when one project backs several repos. */
  repo: string;
  /** Repos the item can be started in, when there is a choice. Unset means `repo`. */
  repos?: string[];
  id: string;
  title: string;
  url: string;
  status: WorkStatus;
  labels: string[];
  /** Keys (see `keyOf`) of rows that must finish first. */
  blockedBy: string[];
  /** Key of the parent item, if any. */
  parent?: string;
  /** Key of the epic the item sits under (its parent, or its parent's), if any. */
  epic?: string;
  /** The epic's title, when known. */
  epicTitle?: string;
  /** 0 (most urgent) to 3, from a provider's own priority field. Unset falls back to the labels. */
  priority?: number;
  /** The provider's item type, such as Jira's `Story` or `Bug`. Unset when the provider has none. */
  type?: string;
  /** ISO timestamp from the provider. Compared as a string, never against now. */
  updatedAt: string;
}

export interface Ranked extends WorkRow {
  key: string;
  rank: number;
  ready: boolean;
  stream: number;
  /** Why this row sits where it does, in rule order. */
  reasons: string[];
  /** The priority rank used (0 most urgent, 9 none): the priority field, else the labels. */
  prio: number;
  /** The priority class's rank (0 first), `Number.MAX_SAFE_INTEGER` with none. */
  classRank: number;
}

/** The repos a row can be started in: its `repos`, else its own repo. */
export const rowRepos = (row: Pick<WorkRow, "repo" | "repos">): readonly string[] => row.repos ?? [row.repo];

/** A Jira key such as `ENG-12` is unique on its own; a bare number needs its repo. */
export const keyOf = (r: Pick<WorkRow, "repo" | "id">): string => (/^[A-Z][A-Z0-9_]*-\d+$/.test(r.id) ? r.id : `${r.repo}#${r.id}`);

const PRIORITY_NAMES: ReadonlyMap<string, number> = new Map([
  ["critical", 0],
  ["high", 1],
  ["medium", 2],
  ["low", 3],
]);

/** `p0`..`p3` or `priority: high|medium|low`. Lower is more urgent; no label sorts last. */
export function priorityOf(labels: string[]): number {
  let best = 9;

  for (const raw of labels) {
    const l = raw.toLowerCase();
    const digit = /^p([0-3])$/.exec(l)?.[1];
    const named = /^priority[:/ -]*(critical|high|medium|low)$/.exec(l)?.[1];
    const n = digit === undefined ? (named === undefined ? undefined : PRIORITY_NAMES.get(named)) : Number(digit);

    if (n === undefined) continue;

    if (n < best) best = n;
  }

  return best;
}

/** Map a board column or issue state to a status. Unknown columns count as todo. */
export function statusFromColumn(column: string | undefined, columns: Record<string, WorkStatus> = {}): WorkStatus {
  if (!column) return "todo";
  const key = column.trim().toLowerCase();

  if (columns[key]) return columns[key];

  if (/^(done|closed|complete|completed|released)$/.test(key)) return "done";

  if (/(progress|doing|review|started)/.test(key)) return "in-progress";

  if (/blocked/.test(key)) return "blocked";

  return "todo";
}

/** Connected components over blocker and parent edges. Numbered by smallest member key, so stable. */
export function streams(rows: WorkRow[]): Map<string, number> {
  const keys = rows.map(keyOf).sort();
  const parent = new Map(keys.map((k) => [k, k]));

  const find = (k: string): string => {
    let root = k;

    while (parent.get(root) !== root) root = parent.get(root)!;
    parent.set(k, root);

    return root;
  };

  const union = (a: string, b: string) => {
    if (!parent.has(a) || !parent.has(b)) return;
    const [ra, rb] = [find(a), find(b)].sort();
    parent.set(rb!, ra!);
  };

  for (const r of rows) {
    for (const b of r.blockedBy) union(keyOf(r), b);

    if (r.parent) union(keyOf(r), r.parent);
  }

  const ids = new Map<string, number>();
  const out = new Map<string, number>();

  for (const k of keys) {
    const root = find(k);

    if (!ids.has(root)) ids.set(root, ids.size + 1);
    out.set(k, ids.get(root)!);
  }

  return out;
}

/** Open, not started, and every blocker known and done. A blocker outside the list counts as open. */
export function isReady(row: WorkRow, byKey: Map<string, WorkRow>): boolean {
  if (row.status !== "todo") return false;

  return row.blockedBy.every((b) => byKey.get(b)?.status === "done");
}

/** A row's class from the priority rules: its name and its place in `priority-classes` (0 first). */
export interface RowClass {
  name: string;
  rank: number;
}

/** No classes: every row ties on class. */
export const noClass = (): RowClass | undefined => undefined;

/**
 * Rules, in order; the first that differs decides:
 *  1. ready before not ready
 *  2. priority field, else label (p0 before p3, none last)
 *  3. priority class from `classOf` (the first class first, none last)
 *  4. unblocks more open items (fan-out)
 *  5. parent already in progress
 *  6. least recently updated first
 *  7. `repo#id` ascending
 */
export function rank(rows: WorkRow[], classOf: (row: WorkRow) => RowClass | undefined = noClass): Ranked[] {
  const open = rows.filter((r) => r.status !== "done");
  const byKey = new Map(rows.map((r) => [keyOf(r), r]));
  const stream = streams(rows);
  const fanOut = new Map<string, number>();

  for (const r of open) for (const b of r.blockedBy) fanOut.set(b, (fanOut.get(b) ?? 0) + 1);

  const scored = open.map((r) => {
    const key = keyOf(r);
    const ready = isReady(r, byKey);
    const prio = r.priority ?? priorityOf(r.labels);
    const cls = classOf(r);
    const unblocks = fanOut.get(key) ?? 0;
    const inProgressParent = r.parent !== undefined && byKey.get(r.parent)?.status === "in-progress";
    const reasons: string[] = [ready ? "ready" : r.status === "in-progress" ? "in progress" : "waiting on blockers"];

    if (prio < 9) reasons.push(`priority p${prio}`);

    if (cls) {
      reasons.push(`class ${cls.name}`);
    }

    if (unblocks > 0) reasons.push(`unblocks ${unblocks}`);

    if (inProgressParent) reasons.push("parent in progress");

    return { r, key, ready, prio, classRank: cls?.rank ?? Number.MAX_SAFE_INTEGER, unblocks, inProgressParent, reasons };
  });

  scored.sort(
    (a, b) =>
      Number(b.ready) - Number(a.ready) ||
      a.prio - b.prio ||
      a.classRank - b.classRank ||
      b.unblocks - a.unblocks ||
      Number(b.inProgressParent) - Number(a.inProgressParent) ||
      (a.r.updatedAt < b.r.updatedAt ? -1 : a.r.updatedAt > b.r.updatedAt ? 1 : 0) ||
      (a.key < b.key ? -1 : a.key > b.key ? 1 : 0),
  );

  return scored.map((s, i) => ({
    ...s.r,
    key: s.key,
    rank: i + 1,
    ready: s.ready,
    stream: stream.get(s.key) ?? 0,
    reasons: s.reasons,
    prio: s.prio,
    classRank: s.classRank,
  }));
}
