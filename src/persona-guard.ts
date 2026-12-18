import { isNumber, isString, type Json } from "./util";

/**
 * Reviewer persona guards as data. Each persona skill says in its frontmatter when it has work to do, so `overbridge review
 * plan` can pick the panel from the changed files and lines instead of the model reading a table. Pure: text in, verdict out.
 *
 * Frontmatter keys (values are JSON; a persona with none of the `guard-*` keys always runs):
 * - `guard-paths`: globs; one changed file matching any is enough.
 * - `guard-files`: globs; a changed file must match one (and `guard-lines`, when set, must match one of its changed lines).
 * - `guard-lines`: a regular expression over the content of changed lines (added or removed) in the `guard-files` files.
 * - `guard-tests`: `include` (default), `exclude` or `only`: whether `guard-files` candidates may be test files.
 * - `guard-exclude`: globs removed from the `guard-files` candidates.
 * - `guard-min-lines`: the diff must change at least this many lines.
 * - `guard-item`: true when the persona needs a work item id for the branch.
 * - `judge-hunks`: true when the persona still decides from the hunks whether it has work; the plan hands it over marked so.
 * - `panel-model`: `sonnet` or `default`; absent means the default model for a built-in persona and `sonnet` for a local one.
 * - `extends`: the name of another persona. The file is then an addendum: it never runs alone, its rules go to that persona's
 *   reviewer, and its own `guard-*` keys widen when that persona runs.
 * The panel table in `mob-review/panel.md` stays the human description of the same guards.
 */

const TestFiles = { Include: "include", Exclude: "exclude", Only: "only" } as const;

type TestFiles = (typeof TestFiles)[keyof typeof TestFiles];

const GUARD_KEYS = ["guard-paths", "guard-files", "guard-lines", "guard-tests", "guard-exclude", "guard-min-lines", "guard-item", "judge-hunks", "panel-model", "extends"] as const;

export type PanelModel = "default" | "sonnet";

export interface PersonaGuard {
  paths: string[];
  files: string[];
  lines?: RegExp;
  tests: TestFiles;
  exclude: string[];
  minLines?: number;
  item: boolean;
  judgeHunks: boolean;
  /** The model it asks for; undefined leaves the plan to pick (the default model for a built-in, `sonnet` for a local persona). */
  model?: PanelModel;
  /** Whether any `guard-*` key is present; with none the persona always runs. */
  declared: boolean;
  /** The persona this file adds rules to, when it is an addendum. */
  extends?: string;
}

/** Globs of test, mock, fixture and story files. */
const TEST_GLOBS: readonly string[] = [
  "**/*.test.*",
  "**/*.spec.*",
  "**/*_test.*",
  "**/test_*.py",
  "**/test/**",
  "**/tests/**",
  "**/__tests__/**",
  "**/__mocks__/**",
  "**/*Test.kt",
  "**/*Test.java",
  "**/*IT.kt",
  "**/*IT.java",
  "**/*.stories.*",
  "**/fixtures/**",
];

export type Front = ReadonlyMap<string, string>;

/** The `key: value` lines of a file's leading `---` block; a value keeps its quotes. */
export function frontmatter(text: string): Front {
  const lines = text.split("\n");

  if (lines[0]?.trim() !== "---") return new Map();
  const end = lines.indexOf("---", 1);
  const out = new Map<string, string>();

  for (const line of lines.slice(1, end < 0 ? undefined : end)) {
    const m = /^([\w-]+):\s*(.*)$/.exec(line);

    if (m?.[1] !== undefined && m[2] !== undefined) out.set(m[1], m[2].trim());
  }

  return out;
}

export interface GuardParse {
  guard: PersonaGuard;
  errors: string[];
}

/** Reads `extends` and `panel-model` into `guard`, adding a message to `errors` for each value that is not valid. */
function parseExtendsAndModel(front: Front, guard: PersonaGuard, errors: string[]): void {
  const base = front.get("extends");

  if (base !== undefined) {
    const name = base.replace(/^["']|["']$/g, "").replace(/^persona-/, "");

    if (/^[a-z0-9][a-z0-9-]*$/.test(name)) {
      guard.extends = name;
    } else {
      errors.push("extends: expected a persona name");
    }
  }

  const model = front.get("panel-model");

  if (model === "default" || model === "sonnet") guard.model = model;
  else if (model !== undefined) errors.push("panel-model: expected default or sonnet");
}

/** The guard in a persona's frontmatter, with a message for each value that is not what its key takes. */
export function parseGuard(front: Front): GuardParse {
  const errors: string[] = [];

  const json = (key: string): Json | undefined => {
    const raw = front.get(key);

    if (raw === undefined) return undefined;

    try {
      return JSON.parse(raw);
    } catch {
      errors.push(`${key}: not valid JSON`);

      return undefined;
    }
  };

  const list = (key: string): string[] => {
    const v = json(key);

    if (v === undefined) return [];

    if (Array.isArray(v) && v.every(isString)) return v;
    errors.push(`${key}: expected a JSON list of strings`);

    return [];
  };

  const guard: PersonaGuard = {
    paths: list("guard-paths"),
    files: list("guard-files"),
    tests: TestFiles.Include,
    exclude: list("guard-exclude"),
    item: json("guard-item") === true,
    judgeHunks: json("judge-hunks") === true,
    declared: GUARD_KEYS.some((k) => k.startsWith("guard-") && front.has(k)),
  };

  parseExtendsAndModel(front, guard, errors);

  const lines = json("guard-lines");

  if (lines !== undefined) {
    try {
      if (!isString(lines)) throw new Error("not a string");
      guard.lines = new RegExp(lines);
    } catch {
      errors.push("guard-lines: expected a JSON string holding a valid regular expression");
    }
  }

  const tests = json("guard-tests");

  if (tests !== undefined) {
    if (tests === TestFiles.Include || tests === TestFiles.Exclude || tests === TestFiles.Only) guard.tests = tests;
    else errors.push(`guard-tests: expected "include", "exclude" or "only"`);
  }

  const min = json("guard-min-lines");

  if (min !== undefined) {
    if (isNumber(min) && Number.isInteger(min) && min > 0) guard.minLines = min;
    else errors.push("guard-min-lines: expected a whole number above 0");
  }

  return { guard, errors };
}

export interface ChangedFile {
  path: string;
  /** The content of each added or removed line, without its `+`/`-`. */
  lines: string[];
}

/** The changed files of a unified diff with their changed lines; `names` (the plan's `files.txt`) fixes which files and in what order, so a file with no hunks still appears. */
export function changedFiles(patch: string, names: readonly string[]): ChangedFile[] {
  const byPath = new Map<string, string[]>(names.map((n) => [n, []]));
  let current: string[] | undefined;
  let inHunk = false;

  for (const line of patch.split("\n")) {
    if (line.startsWith("diff --git ")) {
      // `diff --git a/<path> b/<path>`: the path may hold spaces, so cut at the ` b/` that mirrors the `a/` side
      const rest = line.slice("diff --git a/".length);
      const cut = rest.lastIndexOf(" b/");
      current = byPath.get(cut < 0 ? rest : rest.slice(cut + 3));
      inHunk = false;
    } else if (line.startsWith("@@")) inHunk = true;
    else if (current && inHunk && (line.startsWith("+") || line.startsWith("-"))) current.push(line.slice(1));
  }

  return [...byPath].map(([path, lines]) => ({ path, lines }));
}

const globs = new Map<string, Bun.Glob>();

/** Whether `path` matches any of `patterns`. A leading `**` folder also matches the repo root. */
function matchesAny(path: string, patterns: readonly string[]): boolean {
  return patterns.some((p) => {
    let glob = globs.get(p);

    if (!glob) {
      glob = new Bun.Glob(p);
      globs.set(p, glob);
    }

    return glob.match(path);
  });
}

export const isTestFile = (path: string): boolean => matchesAny(path, TEST_GLOBS);

export interface GuardContext {
  /** Whether a work item id resolves for the branch. */
  hasItem: boolean;
}

export interface GuardVerdict {
  run: boolean;
  /** Why the persona was left out. */
  reason?: string;
}

/** Whether a persona with `guard` has work on `files`. Errs toward running: a guard that cannot tell leaves the call to the persona. */
export function matchGuard(guard: PersonaGuard, files: readonly ChangedFile[], ctx: GuardContext): GuardVerdict {
  if (guard.item && !ctx.hasItem) return { run: false, reason: "no work item resolves for this branch" };
  const changed = files.reduce((n, f) => n + f.lines.length, 0);

  if (guard.minLines !== undefined && changed < guard.minLines) return { run: false, reason: `only ${changed} changed lines (needs ${guard.minLines})` };

  if (guard.paths.length === 0 && guard.files.length === 0) return { run: true };

  if (files.some((f) => matchesAny(f.path, guard.paths))) return { run: true };

  const candidates = files.filter((f) => {
    if (guard.files.length > 0 && !matchesAny(f.path, guard.files)) return false;

    if (matchesAny(f.path, guard.exclude)) return false;
    const test = isTestFile(f.path);

    return guard.tests === TestFiles.Only ? test : guard.tests === TestFiles.Exclude ? !test : true;
  });

  if (guard.files.length === 0 || candidates.length === 0) return { run: false, reason: "no changed file matches its guard" };

  if (guard.lines && !candidates.some((f) => f.lines.some((l) => guard.lines?.test(l)))) return { run: false, reason: "no changed line matches its guard" };

  return { run: true };
}
