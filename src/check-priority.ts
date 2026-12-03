import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { errorMessage, isNumber, isRecord } from "./util";
import { ICON } from "./icons";

/** A check queue class from the root `priority-classes`; the list is highest first. */
export interface PriorityClass {
  name: string;
  /** One column wide, like the agent glyphs, so card rows stay aligned. A two-column emoji pushes the status row one column right. */
  icon: string;
  /** The class a claim gets when no rule or repo setting names one; the first class when none is marked. */
  default?: boolean;
  /** The nice value of the workspace's processes, 1 to 19; unset spreads the classes by rank (`defaultNice`). */
  nice?: number;
  /** On macOS, also run the workspace's processes in Darwin background: efficiency cores and throttled disk I/O. */
  background?: boolean;
}

export const DEFAULT_CLASSES: readonly PriorityClass[] = [
  { name: "high", icon: ICON.High },
  { name: "normal", icon: ICON.Normal, default: true },
  { name: "low", icon: ICON.Low, background: true },
];

/** The lowest nice a workspace gets: the multiplexer and the sidebars stay at 0, above every workspace. */
export const MIN_WORKSPACE_NICE = 1;
export const MAX_NICE = 19;
const NICE_STEP = 4;

/** The nice of the class at `rank` when it sets none: 1, 5, 9, ... up to 19. */
export const defaultNice = (rank: number): number => Math.min(MAX_NICE, MIN_WORKSPACE_NICE + rank * NICE_STEP);

/** What a class asks of the CPU scheduler. */
export interface ClassTarget {
  name: string;
  nice: number;
  background: boolean;
}

/** Every class's target, highest first. */
export const classTargets = (classes: readonly PriorityClass[]): ClassTarget[] =>
  classes.map((c, rank) => ({ name: c.name, nice: c.nice ?? defaultNice(rank), background: c.background === true }));

/** The target of class `name`; an unknown name gets the default class's. */
export function classTarget(classes: readonly PriorityClass[], name: string): ClassTarget {
  const { rank } = classInfo(classes, name);

  return classTargets(classes)[rank] ?? { name, nice: defaultNice(rank), background: false };
}

/** A claim's class as tickets and the sidebar carry it: `rank` 0 starts first. */
export interface ClassInfo {
  name: string;
  rank: number;
  icon: string;
}

export const defaultClassName = (classes: readonly PriorityClass[]): string => (classes.find((c) => c.default) ?? classes[0])?.name ?? "";

/** `name`'s place in `classes`; an unknown name gets the default class's. */
export function classInfo(classes: readonly PriorityClass[], name: string): ClassInfo {
  const at = classes.findIndex((c) => c.name === name);
  const rank = at >= 0 ? at : Math.max(0, classes.findIndex((c) => c.name === defaultClassName(classes)));
  const cls = classes[rank];

  return { name: cls?.name ?? name, rank, icon: cls?.icon ?? "" };
}

/** A config rule: the class for a claim or work item whose facts match every pattern the rule sets. */
export interface PriorityRule {
  priority: string;
  branch?: string;
  item?: string;
  /** The work item's type, such as Jira's `Story`. */
  type?: string;
  /** Matches when any one of the item's labels does. */
  label?: string;
}

/** What the rules can see of a claim or a work item; an unknown fact never matches a pattern. */
export interface ClaimFacts {
  branch?: string | undefined;
  item?: string | undefined;
  type?: string | undefined;
  labels?: readonly string[] | undefined;
}

const matchesAny = (pattern: string | undefined, values: readonly string[] | undefined) => pattern === undefined || (values ?? []).some((v) => new RegExp(pattern).test(v));

const matches = (pattern: string | undefined, value: string | undefined) => matchesAny(pattern, value === undefined ? [] : [value]);

const ruleMatches = (r: PriorityRule, facts: ClaimFacts) =>
  matches(r.branch, facts.branch) && matches(r.item, facts.item) && matches(r.type, facts.type) && matchesAny(r.label, facts.labels);

/** The class name of a claim or work item: the first matching rule, else `fallback`. */
export const priorityOf = (rules: readonly PriorityRule[], fallback: string, facts: ClaimFacts): string => rules.find((r) => ruleMatches(r, facts))?.priority ?? fallback;

/** The settings a repo's class comes from: the root `priority-classes` and its `check-queue` rules and fallback. */
export interface ClassRules {
  classes: readonly PriorityClass[];
  priorityRules: readonly PriorityRule[];
  priority?: string | undefined;
}

/** The class `rules` give these facts: the first matching rule, else the repo's `priority`, else the default class. */
export const queueClass = (rules: ClassRules, facts: ClaimFacts): ClassInfo =>
  classInfo(rules.classes, priorityOf(rules.priorityRules, rules.priority ?? defaultClassName(rules.classes), facts));

/** The class that starts first among `classes`, or undefined for none. */
export const highest = (classes: readonly ClassInfo[]): ClassInfo | undefined => classes.toSorted((a, b) => a.rank - b.rank)[0];

/** Wider than any `queuedAtMs`, so a class's keys never overlap the next class's. */
const CLASS_SPAN_MS = 1e14;

/** Sort keys the @perf check queue view set, by ticket file name. */
export type QueueOverrides = Readonly<Record<string, number>>;

export const defaultKey = (rank: number, queuedAtMs: number) => rank * CLASS_SPAN_MS + queuedAtMs;

/** No `.json` suffix, so `readTickets` never reads it as a ticket. */
const OVERRIDES_FILE = "order.state";

export const overridesPath = (dir: string) => join(dir, OVERRIDES_FILE);

const parseOverrides = (text: string): QueueOverrides => {
  const parsed: unknown = JSON.parse(text);

  if (!isRecord(parsed)) {
    throw new Error(`expected a mapping of ticket name to sort key, got ${JSON.stringify(parsed)}`);
  }

  return Object.fromEntries(Object.entries(parsed).filter((e): e is [string, number] => isNumber(e[1]) && Number.isFinite(e[1])));
};

/** The overrides for sorting; none when the file is missing or unreadable, so a bad file only loses manual moves. */
export function readOverrides(dir: string): QueueOverrides {
  try {
    return parseOverrides(readFileSync(overridesPath(dir), "utf8"));
  } catch {
    return {};
  }
}

/** The overrides for a write: none when missing, a throw when unreadable, so a move never overwrites a file it cannot parse. */
export function readOverridesForWrite(dir: string): QueueOverrides {
  const file = overridesPath(dir);
  let text: string;

  try {
    text = readFileSync(file, "utf8");
  } catch (e) {
    if (e instanceof Error && "code" in e && e.code === "ENOENT") {
      return {};
    }

    throw e;
  }

  try {
    return parseOverrides(text);
  } catch (e) {
    throw new Error(`${file} is not valid (${errorMessage(e)}); fix or delete it to move checks again`, { cause: e });
  }
}

/** Only the @perf check queue view writes this file. */
export function writeOverrides(dir: string, overrides: QueueOverrides) {
  const file = overridesPath(dir);
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(overrides) + "\n");
  renameSync(tmp, file);
}

export const Move = { Up: "up", Down: "down", Top: "top", Bottom: "bottom" } as const;

export type Move = (typeof Move)[keyof typeof Move];

/** Where `index` lands after `move` in a list of `length`, or undefined when it is already there. */
export function movedIndex(length: number, index: number, move: Move): number | undefined {
  const last = length - 1;

  if (index < 0 || index > last) {
    return undefined;
  }

  const target = { [Move.Up]: index - 1, [Move.Down]: index + 1, [Move.Top]: 0, [Move.Bottom]: last }[move];

  return target < 0 || target > last || target === index ? undefined : target;
}

/** `keys` in ascending order with each tie nudged above the key before it, so every check keeps a distinct key. */
export function spreadKeys(keys: readonly number[]): number[] {
  const out: number[] = [];

  for (const k of keys.toSorted((a, b) => a - b)) {
    const prev = out.at(-1);
    out.push(prev !== undefined && k <= prev ? prev + 1 : k);
  }

  return out;
}
