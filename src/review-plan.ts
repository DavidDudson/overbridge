import { join } from "node:path";
import type { ReviewTrigger } from "./history";
import { type ChangedFile, changedFiles, type Front, matchGuard, type PanelModel, parseGuard, type PersonaGuard } from "./persona-guard";
import { CODERABBIT } from "./coderabbit";
import type { ReviewConfig } from "./project-config";
import { OverbridgeError, type RunResult } from "./util";

/**
 * `overbridge review plan`: everything `mob-review` works out before it spawns a reviewer, as data. It writes the diff and
 * the file list once, says whose code this is and whether the branch is behind its base, picks the panel from
 * `review.personas`/`review.exclude` and each persona's guard (`persona-guard.ts`), and saves the Copilot comments already
 * on the PR. The model keeps what needs judgement: personas marked `judge` still decide from the hunks whether they have work.
 * Everything it touches goes through `PlanDeps`, so tests need no git, `gh` or disk.
 */

export const PanelSource = { Built: "built-in", Local: "local" } as const;

export type PanelSource = (typeof PanelSource)[keyof typeof PanelSource];

/** A persona skill found on disk: its name (without `persona-`), where, and its frontmatter. */
export interface PersonaFile {
  name: string;
  source: PanelSource;
  /** The persona's `SKILL.md` or `<name>.md`. */
  path: string;
  front: Front;
}

interface PanelEntry {
  name: string;
  source: PanelSource;
  path: string;
  model: PanelModel;
  /** The persona decides from the hunks whether it has work: a "no" from it is not a malfunction. */
  judge: boolean;
  /** Addenda (`extends` files) whose rules its reviewer reads with its own. */
  addenda?: string[];
}

interface Skipped {
  name: string;
  reason: string;
}

export interface Panel {
  personas: PanelEntry[];
  skipped: Skipped[];
  /** Whether `review.personas` chose the candidates, or the guards alone did. */
  from: "config" | "guards";
  /** `code-review` runs unless `review.exclude` lists it. */
  codeReview: boolean;
  /** The CodeRabbit CLI is a reviewer unless `review.coderabbit.enabled` is false or `review.exclude` lists `coderabbit-cli`. */
  coderabbit: boolean;
}

/**
 * Built-in personas that were merged into another, by old name: a `review.personas` or `review.exclude` list written for
 * the old panel keeps working. `undefined` means the persona was retired with no successor (`review plan`'s `size` took over).
 */
const RENAMED_PERSONAS = {
  comments: "readability",
  naming: "readability",
  typing: "readability",
  "code-quality": "structure",
  architecture: "structure",
  "error-handling": "failure-paths",
  "async-state": "failure-paths",
  resilience: "failure-paths",
  "test-design": "tests",
  a11y: "ui",
  "pr-size": undefined,
} as const satisfies Readonly<Record<string, string | undefined>>;

const successor = (name: string): string | undefined => Object.entries(RENAMED_PERSONAS).find(([old]) => old === name)?.[1];

/** `exclude` with retired names resolved: a merged persona is left out only when every name merged into it is. */
function currentExcludes(exclude: readonly string[], known: ReadonlyMap<string, unknown>): string[] {
  const merged = [...new Set(Object.values(RENAMED_PERSONAS).flatMap((s): string[] => (s === undefined ? [] : [s])))];
  const whole = merged.filter((s) => Object.entries(RENAMED_PERSONAS).every(([old, next]) => next !== s || exclude.includes(old)));

  return [...new Set([...exclude.filter((n) => known.has(n) || !(n in RENAMED_PERSONAS)), ...whole])];
}

/** `names` with each retired built-in name swapped for its successor, deduplicated; a name `known` still answers to stays. */
function currentNames(names: readonly string[], known: ReadonlyMap<string, unknown>): string[] {
  return [...new Set(names.flatMap((n) => (known.has(n) || !(n in RENAMED_PERSONAS) ? [n] : [successor(n)].filter((r): r is string => r !== undefined))))];
}

interface ParsedPersona {
  file: PersonaFile;
  guard: PersonaGuard;
  /** The `extends` key is present, valid or not: such a file never runs as a reviewer of its own. */
  addendum: boolean;
  errors: string[];
}

const parsePersonas = (files: readonly PersonaFile[]): ParsedPersona[] =>
  files.map((p) => {
    const { guard, errors } = parseGuard(p.front);
    // an addendum written for a persona that was merged into another adds to the one it went into
    const base = guard.extends === undefined || successor(guard.extends) === undefined ? guard.extends : successor(guard.extends);

    return { file: p, guard: base === undefined ? guard : { ...guard, extends: base }, addendum: p.front.has("extends"), errors };
  });

/** Why each addendum that cannot apply is left out, then the excluded names that are addenda. */
function addendumSkips(exclude: readonly string[], parsed: readonly ParsedPersona[], addenda: readonly ParsedPersona[], known: ReadonlyMap<string, ParsedPersona>): Skipped[] {
  return [
    ...exclude.flatMap((name) => (parsed.some((p) => p.file.name === name && p.addendum) ? [{ name, reason: "review.exclude" }] : [])),
    ...addenda.flatMap((a): Skipped[] => {
      if (a.guard.extends === undefined) {
        return [{ name: a.file.name, reason: a.errors.find((e) => e.startsWith("extends")) ?? "extends: expected a persona name" }];
      }

      return known.has(a.guard.extends) ? [] : [{ name: a.file.name, reason: `extends ${a.guard.extends}, which is not a persona` }];
    }),
  ];
}

interface GuardScope {
  files: readonly ChangedFile[];
  hasItem: boolean;
  addenda: readonly ParsedPersona[];
}

/** The panel entry for `name`, or why its guard keeps it out. */
function judgePersona(name: string, persona: ParsedPersona, { files, hasItem, addenda }: GuardScope): { entry: PanelEntry } | { skip: Skipped } {
  const { guard } = persona;
  const verdict = matchGuard(guard, files, { hasItem });
  const addendaFor = addenda.filter((a) => a.guard.extends === name);
  // an addendum with a guard of its own widens when the persona runs; one without adds rules only
  const widening = verdict.run ? undefined : addendaFor.find((a) => a.guard.declared && matchGuard(a.guard, files, { hasItem }).run);

  if (!verdict.run && !widening) return { skip: { name, reason: verdict.reason ?? "its guard does not match" } };

  const judge = widening ? widening.guard.judgeHunks : guard.judgeHunks || !guard.declared;
  const base: PanelEntry = { name, source: persona.file.source, path: persona.file.path, model: modelOf(guard, persona.file.source), judge };

  return { entry: addendaFor.length > 0 ? { ...base, addenda: addendaFor.map((a) => a.file.path) } : base };
}

type PanelConfig = Pick<ReviewConfig, "personas" | "exclude"> & { coderabbit?: Pick<ReviewConfig["coderabbit"], "enabled"> };

const coderabbitRuns = (config: PanelConfig, exclude: readonly string[]): boolean =>
  config.coderabbit?.enabled !== false && !exclude.includes(CODERABBIT) && (config.personas === undefined || config.personas.includes(CODERABBIT) || config.coderabbit?.enabled === true);

/** The panel for `files`: candidates from config (or every persona), minus `review.exclude`, then the guards. Throws on a configured name no persona answers to. */
export function selectPanel(config: PanelConfig, builtIn: readonly PersonaFile[], local: readonly PersonaFile[], files: readonly ChangedFile[], hasItem: boolean): Panel {
  const parsed = parsePersonas([...builtIn, ...local]);
  // a local persona with a built-in's name replaces it
  const known = new Map<string, ParsedPersona>(parsed.flatMap((p): [string, ParsedPersona][] => (p.addendum ? [] : [[p.file.name, p]])));
  const exclude = currentExcludes(config.exclude, known);
  const addenda = parsed.filter((p) => p.addendum && !exclude.includes(p.file.name));
  const names = config.personas ? currentNames(config.personas, known) : [...known.keys()].toSorted();
  const unknown = names.filter((n) => !known.has(n) && n !== "code-review" && n !== CODERABBIT);

  if (unknown.length > 0) {
    throw new OverbridgeError(`review.personas names no persona: ${unknown.join(", ")} (built-in: ${builtIn.map((p) => p.name).join(", ")}; local: ${local.map((p) => p.name).join(", ") || "none"})`);
  }

  const personas: PanelEntry[] = [];
  const skipped = addendumSkips(exclude, parsed, addenda, known);

  for (const name of names.filter((n) => n !== "code-review" && n !== CODERABBIT)) {
    const persona = known.get(name);

    if (!persona) continue;

    if (exclude.includes(name)) {
      skipped.push({ name, reason: "review.exclude" });
      continue;
    }

    const result = judgePersona(name, persona, { files, hasItem, addenda });

    if ("skip" in result) skipped.push(result.skip);
    else personas.push(result.entry);
  }

  return { personas, skipped, from: config.personas ? "config" : "guards", codeReview: !exclude.includes("code-review"), coderabbit: coderabbitRuns(config, exclude) };
}

const modelOf = (guard: PersonaGuard, source: PanelSource): PanelModel => guard.model ?? (source === PanelSource.Local ? "sonnet" : "default");

export const Mode = { Branch: "branch", WorkingTree: "working-tree" } as const;

export type Mode = (typeof Mode)[keyof typeof Mode];

export interface PlanInput {
  /** A base the caller named: used as given, before the PR's base and the stack. */
  base?: string;
  /** Where to write `diff.patch` and friends; default under the temp dir, keyed by branch and sha. */
  out?: string;
  defaultBranch: string;
  review: Pick<ReviewConfig, "personas" | "exclude"> & { coderabbit?: Pick<ReviewConfig["coderabbit"], "enabled"> };
  /** What started the panel, kept in the plan for the history record. */
  trigger?: ReviewTrigger;
  /** Most reviewers to start at once, from the config and the agent gate; the panel is planned in waves of this size. Default: all at once. */
  parallel?: number;
}

export interface PlanDeps {
  /** `git <args>` in the repo's worktree. */
  git: (args: string[]) => RunResult;
  /** `gh <args>` in the repo's worktree. */
  gh: (args: string[]) => RunResult;
  write: (file: string, text: string) => void;
  mkdir: (dir: string) => void;
  tmp: string;
  builtIn: PersonaFile[];
  local: PersonaFile[];
  /** The work item id the branch names, if any. */
  itemId: () => string | undefined;
  /** The branch directly below `branch` in its local gh-stack, if it is stacked. */
  stackBelow: (branch: string) => string | undefined;
  /** The tree of the worktree as it is now, changes included. */
  worktreeTree: () => string | undefined;
  /** The tree last marked reviewed for this worktree. */
  reviewedTree: () => string | undefined;
  /** Epoch ms now; the panel's start. Defaults to the clock. */
  now?: () => number;
}

interface BehindInfo {
  count: number;
  /** Changed lines of the branch as it is, and of the diff a merge of the base would leave. */
  lines: number;
  afterMerge: number;
  /** The merge would leave a clearly smaller diff: commits already landed on the base by squash merge. */
  mergeSmaller: boolean;
  conflicts: boolean;
}

export interface Plan {
  empty: boolean;
  scope: { base: string; mode: Mode; dir: string; files: number; stat: string; branch: string; head: string; tree: string };
  /** Added plus removed lines, and whether that reaches `SPLIT_LINES`. */
  size: { lines: number; split: boolean };
  own: boolean;
  behind?: BehindInfo;
  alreadyReviewed: boolean;
  pr: { number: number; url: string; baseRefName: string; isDraft: boolean } | null;
  /** Lines saved to `copilot.jsonl`. */
  copilot: number;
  item: string | null;
  panel: Panel["from"];
  personas: PanelEntry[];
  skipped: Skipped[];
  codeReview: boolean;
  /** Whether `review coderabbit` is part of the panel: start it with the personas. It is not an agent, so it is in no wave. */
  coderabbit: boolean;
  /** Epoch ms the plan was made: the panel's start, and (with the branch and head) its run id. */
  startedAt: number;
  trigger?: ReviewTrigger;
  /** The reviewers to spawn together, in order: personas first, then `code-review` when the plan has it. The next wave starts as the first reports come back. */
  waves: string[][];
}

/** `names` in consecutive groups of at most `size` (all in one group for a size below 1). */
export function waves(names: readonly string[], size: number): string[][] {
  if (names.length === 0) return [];
  const step = size >= 1 ? Math.floor(size) : names.length;

  return Array.from({ length: Math.ceil(names.length / step) }, (_, i) => names.slice(i * step, (i + 1) * step));
}

/** A diff that changes at least this many lines is worth a look at splitting into a stack. */
const SPLIT_LINES = 400;

/** A merge that leaves at most this share of the branch's changed lines means the base already holds the rest. */
const CLEARLY_SMALLER = 0.8;

const sumNumstat = (text: string): number =>
  text
    .split("\n")
    .filter(Boolean)
    .reduce((n, line) => {
      const [add, del] = line.split("\t");

      // a binary file shows `-`: it has no line count
      return n + (Number(add) || 0) + (Number(del) || 0);
    }, 0);

const lastLine = (text: string) => text.split("\n").filter(Boolean).at(-1) ?? "";

interface DiffRange {
  mode: Mode;
  head: string;
  tree: string;
  /** The `git diff` arguments naming what the review covers. */
  range: string[];
}

/** What the review covers: the branch's commits, or the working tree when the branch has none and the tree is dirty. */
function resolveRange(base: string, deps: PlanDeps): DiffRange {
  const git = (...args: string[]) => deps.git(args).stdout;

  // a scope command that fails must not read as an empty diff ("no changes")
  const must = (...args: string[]) => mustGit(deps, args);
  const fetchTarget = base.startsWith("origin/") ? base.slice("origin/".length) : undefined;

  if (fetchTarget) deps.git(["fetch", "origin", fetchTarget, "--quiet"]);
  const ahead = Number(must("rev-list", "--count", `${base}..HEAD`)) || 0;
  const mode = ahead === 0 && git("status", "--porcelain") !== "" ? Mode.WorkingTree : Mode.Branch;
  const head = git("rev-parse", "HEAD");

  if (mode === Mode.Branch) return { mode, head, tree: git("rev-parse", "HEAD^{tree}"), range: ["--merge-base", base, "HEAD"] };

  // diff the snapshot the tree id names, so untracked files are in the scope and in `scope.tree` alike
  const snapshot = deps.worktreeTree();

  if (!snapshot) throw new OverbridgeError("could not snapshot the working tree (git failed or timed out); rerun the review");

  return { mode, head, tree: snapshot, range: [must("merge-base", base, "HEAD"), snapshot] };
}

function mustGit(deps: PlanDeps, args: string[]): string {
  const r = deps.git(args);

  if (!r.ok) throw new OverbridgeError(`git ${args.join(" ")} failed: ${r.stderr || r.stdout || `exit ${r.code}`}`);

  return r.stdout;
}

/** Resolve what a review of the current branch needs. */
export function planReview(input: PlanInput, deps: PlanDeps): Plan {
  const git = (...args: string[]) => deps.git(args).stdout;

  // a scope command that fails must not read as an empty diff ("no changes")
  const must = (...args: string[]) => {
    const r = deps.git(args);

    if (!r.ok) throw new OverbridgeError(`git ${args.join(" ")} failed: ${r.stderr || r.stdout || `exit ${r.code}`}`);

    return r.stdout;
  };

  const branch = git("rev-parse", "--abbrev-ref", "HEAD");
  const pr = readPr(deps);
  const base = baseRef(input, deps, branch, pr);
  const { mode, head, tree, range } = resolveRange(base, deps);

  const dir = input.out ?? join(deps.tmp, `mob-${branch.replaceAll("/", "-")}-${head.slice(0, 7)}${mode === Mode.WorkingTree ? "-wt" : ""}`);
  deps.mkdir(dir);
  const names = must("diff", "--name-only", ...range).split("\n").filter(Boolean);
  const patch = must("diff", ...range);
  deps.write(join(dir, "files.txt"), names.length ? `${names.join("\n")}\n` : "");
  deps.write(join(dir, "diff.patch"), patch ? `${patch}\n` : "");
  const itemId = deps.itemId();
  const files = changedFiles(patch, names);
  const changed = files.reduce((n, f) => n + f.lines.length, 0);
  const panel = selectPanel(input.review, deps.builtIn, deps.local, files, itemId !== undefined);

  const plan: Plan = {
    empty: names.length === 0,
    scope: { base, mode, dir, files: names.length, stat: lastLine(git("diff", "--stat", ...range)), branch, head, tree },
    size: { lines: changed, split: changed >= SPLIT_LINES },
    own: mode === Mode.WorkingTree || isOwn(deps, base),
    alreadyReviewed: deps.reviewedTree() === tree,
    pr,
    copilot: pr && mode === Mode.Branch ? saveCopilot(deps, dir, pr.number) : 0,
    item: itemId ?? null,
    panel: panel.from,
    personas: panel.personas,
    skipped: panel.skipped,
    codeReview: panel.codeReview,
    coderabbit: panel.coderabbit,
    startedAt: deps.now?.() ?? Date.now(),
    waves: waves([...panel.personas.map((p) => p.name), ...(panel.codeReview ? ["code-review"] : [])], input.parallel ?? 0),
  };

  if (input.trigger) plan.trigger = input.trigger;

  const behind = readBehind(deps, base, range);

  if (behind) plan.behind = behind;
  deps.write(join(dir, "plan.json"), `${JSON.stringify(plan)}\n`);

  return plan;
}

function readPr(deps: PlanDeps): Plan["pr"] {
  const r = deps.gh(["pr", "view", "--json", "number,url,baseRefName,isDraft"]);

  if (!r.ok || !r.stdout) return null;

  try {
    // SAFETY: `gh pr view --json number,url,baseRefName,isDraft` prints exactly these fields
    return JSON.parse(r.stdout) as NonNullable<Plan["pr"]>;
  } catch {
    return null;
  }
}

/** The ref to diff against: a base the caller named, else the PR's base, else the branch below in the stack, else the default branch. */
function baseRef(input: PlanInput, deps: PlanDeps, branch: string, pr: Plan["pr"]): string {
  if (input.base) return input.base;

  if (pr && pr.baseRefName !== input.defaultBranch) return `origin/${pr.baseRefName}`;
  const below = deps.stackBelow(branch);

  // the layer below may not be pushed yet, so it is used as the local branch
  return below ?? `origin/${input.defaultBranch}`;
}

/** Every commit the branch adds is by the git user. In doubt (no commits, no user) it is someone else's. */
function isOwn(deps: PlanDeps, base: string): boolean {
  const me = deps.git(["config", "user.email"]).stdout;
  const mergeBase = deps.git(["merge-base", base, "HEAD"]).stdout;
  const authors = deps.git(["log", "--format=%ae", `${mergeBase}..HEAD`]).stdout.split("\n").filter(Boolean);

  return me !== "" && authors.length > 0 && authors.every((a) => a === me);
}

function readBehind(deps: PlanDeps, base: string, range: string[]): BehindInfo | undefined {
  const count = Number(deps.git(["rev-list", "--count", `HEAD..${base}`]).stdout) || 0;

  if (count === 0) return undefined;
  const lines = sumNumstat(deps.git(["diff", "--numstat", ...range]).stdout);
  const merged = deps.git(["merge-tree", "--write-tree", base, "HEAD"]);
  const tree = merged.stdout.split("\n")[0] ?? "";
  const afterMerge = tree ? sumNumstat(deps.git(["diff", "--numstat", base, tree]).stdout) : lines;

  return { count, lines, afterMerge, mergeSmaller: afterMerge <= lines * CLEARLY_SMALLER, conflicts: !merged.ok };
}

/** Every Copilot comment and review body on the PR, resolved and outdated ones included, one JSON object per line. Resolves the line count. */
function saveCopilot(deps: PlanDeps, dir: string, pr: number): number {
  const inline = deps.gh(["api", "--paginate", `repos/{owner}/{repo}/pulls/${pr}/comments`, "--jq", '.[] | select(.user.login | test("copilot"; "i")) | {path, line: (.line // .original_line), body}']);

  // review bodies carry the low-confidence comments Copilot lists with a file and line instead of posting them inline
  const bodies = deps.gh(["api", "--paginate", `repos/{owner}/{repo}/pulls/${pr}/reviews`, "--jq", '.[] | select(.user.login | test("copilot"; "i")) | select(.body != "") | {path: null, line: null, body}']);
  const text = [inline.stdout, bodies.stdout].filter(Boolean).join("\n");
  deps.write(join(dir, "copilot.jsonl"), text ? `${text}\n` : "");

  return text ? text.split("\n").length : 0;
}
