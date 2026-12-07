import { posix } from "node:path";
import { frontmatter, GUARD_KEYS, parseGuard } from "./persona-guard";

/**
 * `overbridge skills lint`: the mechanical checks on skill files, so `update-personas` and reviewers do not repeat them by
 * hand. Pure: the files' text goes in, `file:line: message` problems come out. Checks:
 * - a relative markdown link, or a backticked sibling `name.md`, must point at a file that exists;
 * - a `Step N` reference must name a step some file of that skill defines (a heading `## Step N` or `## N.`);
 * - a persona skill: `name` is its folder, `disable-model-invocation: true`, sections in order (Guard, Scope, What you review,
 *   Out of lane, Severity, Output), the Output line names the persona, valid guard keys, and a row in `mob-review/panel.md`
 *   (and no row without a persona); a `persona-*` it names must exist.
 */

export interface LintInput {
  /** Every skill file's text by path relative to the lint root, with `/` separators. */
  files: ReadonlyMap<string, string>;
  /** Whether a non-markdown path (a script, an image) exists, for links to it. */
  exists: (path: string) => boolean;
  /** Persona names (`persona-<name>`) that exist outside the linted files, such as the installed built-ins: a reference to one is not dangling. */
  knownPersonas?: ReadonlySet<string>;
}

export interface Problem {
  file: string;
  line: number;
  message: string;
}

export const formatProblem = (p: Problem): string => `${p.file}:${p.line}: ${p.message}`;

/** Backticked names that read as a file but are not one of a skill's own files. */
const NOT_SIBLINGS: ReadonlySet<string> = new Set(["SKILL.md", "CLAUDE.md", "AGENTS.md", "README.md", "HANDOFF.md", "MEMORY.md", "SOUL.md"]);

/** The H2 sections a persona has, in order. */
export const PERSONA_SECTIONS: readonly string[] = ["Guard", "Scope", "What you review", "Out of lane", "Severity", "Output"];

const PERSONA_DIR = /^(?:.*\/)?skills\/(persona-[\w-]+)\/SKILL\.md$/;

const skillDirOf = (path: string): string | undefined => /^(.*\/skills\/[^/]+)\//.exec(path)?.[1];

const lineOf = (text: string, index: number): number => text.slice(0, index).split("\n").length;

/** The line numbers of text outside fenced code blocks, with the line. */
function proseLines(text: string): { n: number; line: string }[] {
  let fenced = false;

  return text.split("\n").flatMap((line, i) => {
    if (/^\s*```/.test(line)) {
      fenced = !fenced;

      return [];
    }

    return fenced ? [] : [{ n: i + 1, line }];
  });
}

const resolves = (input: LintInput, from: string, target: string): boolean => {
  const path = posix.normalize(posix.join(posix.dirname(from), target));

  return input.files.has(path) || input.exists(path);
};

function linkProblems(input: LintInput, file: string, text: string): Problem[] {
  const out: Problem[] = [];

  for (const { n, line } of proseLines(text)) {
    for (const m of line.matchAll(/\[[^\]]*\]\(([^)\s]+)\)/g)) {
      const target = (m[1] ?? "").split("#")[0] ?? "";

      if (target === "" || /^[a-z][a-z0-9+.-]*:/i.test(target)) continue;

      if (!resolves(input, file, target)) out.push({ file, line: n, message: `link target ${target} does not exist` });
    }

    for (const m of line.matchAll(/`([\w-]+\.md)`/g)) {
      const name = m[1] ?? "";

      if (!isRepoDoc(name) && !hasFileNamed(input, name)) out.push({ file, line: n, message: `\`${name}\` is not a skill file` });
    }
  }

  return out;
}

/** A name in capitals (`CONTRIBUTING.md`) that no skill holds is a doc of the repo the skill runs in. */
const isRepoDoc = (name: string): boolean => NOT_SIBLINGS.has(name) || /^[A-Z][A-Z_]*\.md$/.test(name);

/** Some skill holds a file with this name: a pointer such as "the `workspace` skill's `items.md`" may cross skills. */
const hasFileNamed = (input: LintInput, name: string): boolean => [...input.files.keys()].some((p) => p.endsWith(`/${name}`));

/** Step numbers a skill's files define, by skill folder. */
function stepsByDir(input: LintInput): Map<string, Set<number>> {
  const out = new Map<string, Set<number>>();

  for (const [path, text] of input.files) {
    const dir = skillDirOf(path);

    if (!dir) continue;
    const steps = out.get(dir) ?? new Set<number>();

    for (const m of text.matchAll(/^#{1,6}\s+(?:Step\s+)?(\d+)\b/gim)) steps.add(Number(m[1]));
    out.set(dir, steps);
  }

  return out;
}

function stepProblems(input: LintInput, steps: Map<string, Set<number>>, file: string, text: string): Problem[] {
  const dir = skillDirOf(file);
  const defined = dir ? steps.get(dir) : undefined;
  const out: Problem[] = [];
  const own = dir?.split("/").at(-1);
  const others = [...new Set([...input.files.keys()].flatMap((p) => skillDirOf(p)?.split("/").at(-1) ?? []))].filter((name) => name !== own);

  if (!defined) return out;

  for (const { n, line } of proseLines(text)) {
    for (const m of line.matchAll(/\bStep\s+(\d+)\b(?!\s+(?:of|in)\b)/g)) {
      const num = Number(m[1]);
      const before = line.slice(0, m.index);

      // "mob-review Step 7" names a step of another skill
      if (others.some((name) => before.includes(name))) continue;

      if (!defined.has(num)) out.push({ file, line: n, message: `Step ${num} is not defined in this skill (no "## Step ${num}" or "## ${num}." heading)` });
    }
  }

  return out;
}

const personaName = (file: string): string | undefined => PERSONA_DIR.exec(file)?.[1];

/** Persona skills that panel.md lists, by persona folder name. */
function panelRows(panel: string | undefined): Map<string, number> {
  const rows = new Map<string, number>();

  if (panel === undefined) return rows;

  for (const [i, line] of panel.split("\n").entries()) {
    const m = /^\|\s*`(persona-[\w-]+)`\s*\|/.exec(line);

    if (m?.[1]) rows.set(m[1], i + 1);
  }

  return rows;
}

function personaProblems(input: LintInput, file: string, text: string, panel: Map<string, number> | undefined, panelFile: string | undefined): Problem[] {
  const folder = personaName(file);

  if (!folder) return [];
  const out: Problem[] = [];
  const problem = (line: number, message: string) => out.push({ file, line, message });
  const front = frontmatter(text);

  if (front.get("name") !== folder) problem(2, `name must be ${folder}, found ${front.get("name") ?? "none"}`);

  if (front.get("disable-model-invocation") !== "true") problem(1, "disable-model-invocation: true is required, so only mob-review starts a persona");
  const { errors, guard } = parseGuard(front);

  for (const e of errors) problem(1, e);

  for (const key of front.keys()) {
    if (key.startsWith("guard-") && !GUARD_KEYS.some((k) => k === key)) problem(1, `unknown guard key ${key}`);
  }

  out.push(...personaRefProblems(input, file, text, folder));

  // an addendum adds rules to another persona's reviewer: it has no guard, sections or output of its own to check
  if (guard.extends !== undefined) {
    const target = `persona-${guard.extends}`;

    if (!input.files.has(file.replace(folder, target)) && !input.knownPersonas?.has(target)) {
      problem(1, `extends ${guard.extends}, but ${target} does not exist`);
    }

    return out;
  }

  if (![...front.keys()].some((k) => k.startsWith("guard-"))) problem(1, "no guard-* key: a built-in persona needs a machine guard (guard-paths or guard-files)");

  const headings = [...text.matchAll(/^## (.+)$/gm)].map((m) => ({ title: (m[1] ?? "").trim(), line: lineOf(text, m.index) }));
  let at = -1;

  for (const section of PERSONA_SECTIONS) {
    const found = headings.findIndex((h) => h.title.startsWith(section));

    if (found < 0) problem(1, `missing section "## ${section}"`);
    else if (found < at) problem(headings[found]?.line ?? 1, `section "${section}" is out of order (expected ${PERSONA_SECTIONS.join(", ")})`);
    else at = found;
  }

  if (!text.includes(`"persona":"${folder}"`)) problem(lineOf(text, text.indexOf("## Output")), `the Output JSON line must name "persona":"${folder}"`);

  if (panel && !panel.has(folder)) problem(1, `no row for ${folder} in ${panelFile}`);

  return out;
}

function personaRefProblems(input: LintInput, file: string, text: string, folder: string): Problem[] {
  return [...text.matchAll(/`?(persona-[\w-]+)`?/g)].flatMap((m) => {
    const ref = m[1] ?? "";

    // `persona-common.md` is a file next to the personas, not a persona
    if (text.startsWith(".md", m.index + m[0].length) || ref === folder || ref.endsWith("-") || input.files.has(file.replace(folder, ref)) || input.knownPersonas?.has(ref)) {
      return [];
    }

    return [{ file, line: lineOf(text, m.index), message: `${ref} does not exist` }];
  });
}

/** Commands no skill may tell an agent to run: nothing waits on CI, since the watch brings the workspace back. */
const RETIRED_COMMANDS: readonly { re: RegExp; why: string }[] = [{ re: /\bci wait\b/g, why: "`ci wait` does not exist: end the flow at the push and leave CI to the watch" }];

function retiredProblems(file: string, text: string): Problem[] {
  return RETIRED_COMMANDS.flatMap(({ re, why }) => [...text.matchAll(re)].map((m) => ({ file, line: lineOf(text, m.index), message: why })));
}

/** Every problem in `input`, ordered by file and line. */
export function lintSkills(input: LintInput): Problem[] {
  const panelFile = [...input.files.keys()].find((p) => p.endsWith("skills/mob-review/panel.md"));
  const panel = panelFile ? panelRows(input.files.get(panelFile)) : undefined;
  const steps = stepsByDir(input);
  const out: Problem[] = [];

  for (const [file, text] of input.files) {
    out.push(...linkProblems(input, file, text), ...stepProblems(input, steps, file, text), ...personaProblems(input, file, text, panel, panelFile), ...retiredProblems(file, text));
  }

  if (panel && panelFile) {
    for (const [name, line] of panel) {
      if (!input.files.has(panelFile.replace("mob-review/panel.md", `${name}/SKILL.md`))) out.push({ file: panelFile, line, message: `row for ${name} but no such persona skill` });
    }
  }

  return out.toSorted((a, b) => a.file.localeCompare(b.file) || a.line - b.line);
}
