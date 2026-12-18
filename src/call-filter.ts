/**
 * Filters that surface problem calls in the Stats tab's call views (bash, repl, tool calls, check runs, commands) and in
 * `overbridge history --by calls|commands`. Pure: a `CallFilter` is the pane's one-at-a-time choice, `Criteria` what a
 * filter means (the CLI combines them), and `filterCalls`/`filterChecks`/`filterCommands` apply it.
 */
import { formatDuration } from "./check-estimate";
import { Outcome, outcomeOf } from "./check-queue";
import type { CommandRow } from "./history-report";
import type { RecentCheck } from "./checks";
import type { RecentCall } from "./recent-calls";

export const FilterKind = { All: "all", Slow: "slow", Failed: "failed", Retried: "retried", Large: "large" } as const;

export type FilterKind = (typeof FilterKind)[keyof typeof FilterKind];

/** The filters each view offers, in the order `/` cycles them. Commands are folded rows, so they have no per-call retry or output size. */
export const CALL_KINDS: readonly FilterKind[] = [FilterKind.All, FilterKind.Slow, FilterKind.Failed, FilterKind.Retried, FilterKind.Large];
export const CHECK_KINDS: readonly FilterKind[] = [FilterKind.All, FilterKind.Slow, FilterKind.Failed, FilterKind.Retried];
export const COMMAND_KINDS: readonly FilterKind[] = [FilterKind.All, FilterKind.Slow, FilterKind.Failed];

/** The slow thresholds `t` cycles (ms), and the large-output ones (characters). */
const SLOW_STEPS: readonly number[] = [10_000, 30_000, 60_000, 300_000];
const LARGE_STEPS: readonly number[] = [10_000, 50_000, 200_000];

const DEFAULT_SLOW_MS = 60_000;
const DEFAULT_LARGE_CHARS = 50_000;

/** What the pane has chosen: one kind, and the threshold each threshold-kind keeps. */
export interface CallFilter {
  kind: FilterKind;
  slowMs: number;
  largeChars: number;
}

export const initialFilter = (): CallFilter => ({ kind: FilterKind.All, slowMs: DEFAULT_SLOW_MS, largeChars: DEFAULT_LARGE_CHARS });

/** The next kind of `kinds` after the current one; a kind the list lacks starts it over. */
export function nextKind(filter: CallFilter, kinds: readonly FilterKind[]): CallFilter {
  const at = kinds.indexOf(filter.kind);

  return { ...filter, kind: kinds[(at + 1) % kinds.length] ?? FilterKind.All };
}

const stepAfter = (steps: readonly number[], value: number) => steps.find((s) => s > value) ?? steps[0]!;

/** The next threshold of the active kind, or the filter unchanged when its kind has none. */
export function nextThreshold(filter: CallFilter): CallFilter {
  if (filter.kind === FilterKind.Slow) return { ...filter, slowMs: stepAfter(SLOW_STEPS, filter.slowMs) };

  if (filter.kind === FilterKind.Large) return { ...filter, largeChars: stepAfter(LARGE_STEPS, filter.largeChars) };

  return filter;
}

const compactChars = (n: number) => (n >= 1000 ? `${Math.round(n / 1000)}k` : String(n));

/** The header words for a filter: "" for none, else "slow > 1m". */
export function filterNote(filter: CallFilter): string {
  if (filter.kind === FilterKind.Slow) return `slow > ${formatDuration(filter.slowMs)}`;

  if (filter.kind === FilterKind.Large) return `output > ${compactChars(filter.largeChars)} chars`;

  return filter.kind === FilterKind.All ? "" : filter.kind;
}

/** What a filter keeps. Each field is a condition; every one set must hold. */
export interface Criteria {
  slowerThanMs?: number | undefined;
  failed?: boolean | undefined;
  retried?: boolean | undefined;
  largerThanChars?: number | undefined;
}

export const criteriaOf = (filter: CallFilter): Criteria => {
  switch (filter.kind) {
    case FilterKind.Slow:
      return { slowerThanMs: filter.slowMs };
    case FilterKind.Failed:
      return { failed: true };
    case FilterKind.Retried:
      return { retried: true };
    case FilterKind.Large:
      return { largerThanChars: filter.largeChars };
    default:
      return {};
  }
};

const isEmptyCriteria = (c: Criteria) => c.slowerThanMs === undefined && !c.failed && !c.retried && c.largerThanChars === undefined;

/** `30s`, `1m`, `1.5h`, `500ms` or bare seconds as milliseconds; undefined when it is none of those. */
export function parseDuration(text: string): number | undefined {
  const m = /^(\d+(?:\.\d+)?)(ms|s|m|h)?$/.exec(text.trim());

  if (!m) return undefined;

  const unit = { ms: 1, s: 1000, m: 60_000, h: 3_600_000 }[m[2] ?? "s"]!;
  const ms = Math.round(Number(m[1]) * unit);

  return ms > 0 ? ms : undefined;
}

/** `50k`, `2m` or a bare number as a character count; undefined when it is none of those. */
export function parseSize(text: string): number | undefined {
  const m = /^(\d+(?:\.\d+)?)([km])?$/i.exec(text.trim());

  if (!m) return undefined;

  const n = Math.round(Number(m[1]) * ({ k: 1000, m: 1_000_000 }[(m[2] ?? "").toLowerCase()] ?? 1));

  return n > 0 ? n : undefined;
}

interface RetryAccessors<T> {
  group: (t: T) => string;
  kindOf: (t: T) => string | undefined;
  start: (t: T) => number;
  end: (t: T) => number;
  id: (t: T) => string;
}

/** Ids of the entries whose next entry in the same group (and turn, when it has one) has the same kind of call. `kindOf` returning undefined means unknown, never a retry. */
function retriedOf<T>(items: readonly T[], by: RetryAccessors<T>): Set<string> {
  const { group, kindOf, start, end, id } = by;
  const byGroup = new Map<string, T[]>();

  for (const item of items) byGroup.set(group(item), [...(byGroup.get(group(item)) ?? []), item]);

  const retried = new Set<string>();

  for (const list of byGroup.values()) {
    const sorted = list.toSorted((a, b) => start(a) - start(b));

    sorted.forEach((item, i) => {
      const own = kindOf(item);
      const next = sorted.slice(i + 1).find((n) => start(n) >= end(item));

      if (own !== undefined && next && kindOf(next) === own) retried.add(id(item));
    });
  }

  return retried;
}

const callKind = (c: RecentCall) => {
  const word = c.pattern ?? c.label;

  return word ? `${c.tool}:${word}` : undefined;
};

/** The calls `criteria` keeps, in their order. A call with no end yet is never slow; one with no recorded output size is never large. */
export function filterCalls(calls: readonly RecentCall[], criteria: Criteria): RecentCall[] {
  if (isEmptyCriteria(criteria)) return [...calls];

  const retried = criteria.retried
    ? retriedOf(calls, { group: (c) => `${c.ws}#${c.turn}`, kindOf: callKind, start: (c) => c.start, end: (c) => c.end ?? c.start, id: (c) => `${c.ws}@${c.id}` })
    : undefined;

  return calls.filter(
    (c) =>
      (criteria.slowerThanMs === undefined || (c.end !== undefined && c.end - c.start > criteria.slowerThanMs)) &&
      (!criteria.failed || c.failed) &&
      (retried === undefined || retried.has(`${c.ws}@${c.id}`)) &&
      (criteria.largerThanChars === undefined || (c.out ?? 0) + (c.err ?? 0) > criteria.largerThanChars),
  );
}

/** The check runs `criteria` keeps: slow is run time; failed is any outcome but a pass; retried is a later run of the same command in the same repo and workspace. */
export function filterChecks(rows: readonly RecentCheck[], criteria: Criteria): RecentCheck[] {
  if (isEmptyCriteria(criteria)) return [...rows];

  // a check run has no recorded output size
  if (criteria.largerThanChars !== undefined) return [];

  const key = (r: RecentCheck) => `${r.ws}@${r.record.at}@${r.record.full ?? r.record.command}`;
  const retried = criteria.retried ? retriedOf(rows, { group: (r) => r.ws, kindOf: (r) => `${r.record.repo}:${r.record.full ?? r.record.command}`, start: (r) => r.record.at - r.record.runMs, end: (r) => r.record.at, id: key }) : undefined;

  return rows.filter(
    (r) =>
      (criteria.slowerThanMs === undefined || r.record.runMs > criteria.slowerThanMs) &&
      (!criteria.failed || outcomeOf(r.record) !== Outcome.Passed) &&
      (retried === undefined || retried.has(key(r))),
  );
}

/** The folded command rows `criteria` keeps: slow is the worst run, failed is any failed run. Retried and large need single calls, so they keep nothing. */
export function filterCommands(rows: readonly CommandRow[], criteria: Criteria): CommandRow[] {
  if (criteria.retried || criteria.largerThanChars !== undefined) return [];

  return rows.filter((r) => (criteria.slowerThanMs === undefined || r.maxMs > criteria.slowerThanMs) && (!criteria.failed || r.failed > 0));
}
