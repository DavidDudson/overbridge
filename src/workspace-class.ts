import { itemIdOf } from "./pm";
import type { Provider } from "./pm/provider";
import type { PriorityClass, PriorityRule, ProjectConfig, ProjectManagement } from "./project-config";

/** One claimed repo of a workspace, as the class rules see it. */
export interface ClaimContext {
  config: ProjectConfig;
  dir: string;
  branch?: string | undefined;
  /** The registered repo name, so `type` and `label` rules can look up the claim's item. */
  repo?: string | undefined;
}

type MakeProvider = (pm: ProjectManagement, dir: string) => Provider;

/** The type and labels of `item` in `repo`, or undefined when nothing has read the item; production callers pass `worklistFacts`. */
export type FactsOf = (repo: string, item: string) => Pick<ClaimFacts, "type" | "labels"> | undefined;

const needsItemFacts = (config: ProjectConfig) => config.checkQueue.priorityRules.some((r) => r.type !== undefined || r.label !== undefined);

/** The class of one claim: its repo's first matching rule, else the repo's `priority`, else the default class. */
function claimClass({ config, dir, branch, repo }: ClaimContext, factsOf: FactsOf, make?: MakeProvider): ClassInfo {
  const item = itemIdOf(config.projectManagement, dir, branch, make) || undefined;
  const known = item && repo && needsItemFacts(config) ? factsOf(repo, item) : undefined;

  return queueClass(config.checkQueue, { ...known, branch, item });
}

/** A workspace's class: the highest of its claims', so its card and every check it queues agree. */
export const workspaceClass = (claims: readonly ClaimContext[], factsOf: FactsOf, make?: MakeProvider): ClassInfo | undefined =>
  highest(claims.map((c) => claimClass(c, factsOf, make)));

/** A claim's class as tickets and the sidebar carry it: `rank` 0 starts first. */
export interface ClassInfo {
  name: string;
  rank: number;
  icon: string;
}

const defaultClassName = (classes: readonly PriorityClass[]): string => (classes.find((c) => c.default) ?? classes[0])?.name ?? "";

/** `name`'s place in `classes`; an unknown name gets the default class's. */
function classInfo(classes: readonly PriorityClass[], name: string): ClassInfo {
  const at = classes.findIndex((c) => c.name === name);
  const rank = at >= 0 ? at : Math.max(0, classes.findIndex((c) => c.name === defaultClassName(classes)));
  const cls = classes[rank];

  return { name: cls?.name ?? name, rank, icon: cls?.icon ?? "" };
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
const priorityOf = (rules: readonly PriorityRule[], fallback: string, facts: ClaimFacts): string => rules.find((r) => ruleMatches(r, facts))?.priority ?? fallback;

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
