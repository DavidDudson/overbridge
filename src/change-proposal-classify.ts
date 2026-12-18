/**
 * Which edits go through `overbridge propose`: rules, docs, markdown and comments. Code does not, so a proposal that touches code is
 * refused and the agent makes that edit as usual. Pure: it reads one file's unified diff and its path.
 */
import { addedComments, isDocsPath } from "./comment-detect";

export const Kind = { Rules: "rules", Docs: "docs", Markdown: "markdown", Comments: "comments", Code: "code", Other: "other" } as const;

export type Kind = (typeof Kind)[keyof typeof Kind];

/** Agent instructions: CLAUDE.md and its kin, the agent folders, skills, and the other tools' rule files. */
const RULES = /(^|\/)(CLAUDE|AGENTS|GEMINI)\.md$|(^|\/)\.(claude|agents|cursor|windsurf)\/|(^|\/)\.cursorrules$|(^|\/)\.github\/(copilot-instructions\.md|instructions\/)|(^|\/)skills\/[^/]+\/.+\.md$/i;

/** The header lines before the first hunk that a proposal may carry: a rename, a symlink or a mode change is not a text edit. */
const PLAIN_HEADER = /^(index |(new|deleted) file mode 100644$)/;

const PROSE = /\.(rst|adoc)$/i;

const MARKDOWN = /\.(md|mdx|markdown)$/i;

/** One line of a hunk. `line` is its number in the new file for a context or added line, in the old file for a removed one. */
interface PatchLine {
  sign: "+" | "-" | " ";
  text: string;
  line: number;
}

/** Either a value or the reason there is none. */
interface Failure {
  ok: false;
  error: string;
}

export type Fallible<T> = { ok: true; value: T } | Failure;

const bad = (error: string): Failure => ({ ok: false, error });

/** A diff of exactly one file. */
export interface ParsedPatch {
  file: string;
  /** Whether the diff creates the file. */
  created: boolean;
  lines: PatchLine[];
  /** The first changed line in the new file: where an editor lands. */
  firstChange: number;
}

const HUNK = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

const strip = (path: string): string => path.replace(/\t.*$/, "").replace(/^[ab]\//, "");

/** Where `parsePatch` is in the diff: the lines kept so far, the headers seen and the line numbers of the hunk being read. */
interface PatchScan {
  lines: PatchLine[];
  from?: string;
  to?: string;
  inHunk: boolean;
  oldNo: number;
  newNo: number;
  files: number;
}

/** A line before the first hunk: a header to note, or a refusal for anything else. */
function scanHeader(s: PatchScan, raw: string): Failure | undefined {
  if (raw.startsWith("diff --git ")) s.files++;
  else if (raw.startsWith("--- ")) s.from = strip(raw.slice(4));
  else if (raw.startsWith("+++ ")) s.to = strip(raw.slice(4));
  else if (raw !== "" && !PLAIN_HEADER.test(raw)) return bad(`unsupported line before the first hunk: ${raw.slice(0, 40)}`);

  return undefined;
}

/** Whether row `i` starts a second file: git's own line, or --- +++ @@ in a row (a removed line that starts with "-- " is never followed by both). */
function startsAnotherFile(rows: readonly string[], i: number): boolean {
  const raw = rows[i]!;

  return raw.startsWith("diff --git ") || (raw.startsWith("--- ") && (rows[i + 1] ?? "").startsWith("+++ ") && HUNK.test(rows[i + 2] ?? ""));
}

/** A line inside a hunk: kept with its number, or a refusal for one a diff cannot hold. */
function scanBody(s: PatchScan, raw: string): Failure | undefined {
  const sign = raw[0];

  if (sign === "+") s.lines.push({ sign, text: raw.slice(1), line: s.newNo++ });
  else if (sign === "-") s.lines.push({ sign, text: raw.slice(1), line: s.oldNo++ });
  else if (sign === " " || raw === "") {
    s.lines.push({ sign: " ", text: raw.slice(1), line: s.newNo++ });
    s.oldNo++;
  } else if (sign !== "\\") return bad(`unexpected line in the diff: ${raw.slice(0, 40)}`);

  return undefined;
}

/** The first changed line in the new file: where an editor lands. */
function firstChangeOf(lines: readonly PatchLine[]): number {
  const firstChanged = lines.find((l) => l.sign !== " ");
  const firstNewSide = lines.find((l) => l.sign === "+") ?? lines.find((l) => l.sign === " ");

  return Math.max(1, firstChanged?.sign === "+" ? firstChanged.line : firstNewSide?.line ?? 1);
}

/** The scanned diff as one file's patch, or the reason it is not. */
function finishPatch(s: PatchScan): Fallible<ParsedPatch> {
  if (s.files > 1) return bad("the diff covers more than one file");

  const created = s.from === "/dev/null";
  const file = created ? s.to : s.to === "/dev/null" ? s.from : s.to ?? s.from;

  if (!file || file === "/dev/null") return bad("the diff names no file: it needs --- and +++ headers");

  if (file.startsWith("/") || file.split("/").includes("..")) return bad(`${file}: the path must be inside the repo`);

  if (!s.lines.some((l) => l.sign !== " ")) return bad("the diff changes nothing");

  return { ok: true, value: { file, created, lines: s.lines, firstChange: firstChangeOf(s.lines) } };
}

/** The diff's one file and its lines, or the reason it cannot be used. */
export function parsePatch(diff: string): Fallible<ParsedPatch> {
  const s: PatchScan = { lines: [], inHunk: false, oldNo: 0, newNo: 0, files: 0 };
  const rows = diff.replace(/\r?\n$/, "").split("\n");

  for (const [i, raw] of rows.entries()) {
    const hunk = HUNK.exec(raw);

    if (hunk) {
      s.inHunk = true;
      s.oldNo = Number(hunk[1]);
      s.newNo = Number(hunk[2]);
      continue;
    }

    if (!s.inHunk) {
      const problem = scanHeader(s, raw);

      if (problem) return problem;
      continue;
    }

    if (startsAnotherFile(rows, i)) return bad("the diff covers more than one file");
    const problem = scanBody(s, raw);

    if (problem) return problem;
  }

  return finishPatch(s);
}

/** The diff with each change undone: + and - swapped and the hunk headers' sides swapped. Only the body matters to `addedComments`. */
export function reversed(diff: string): string {
  return diff
    .split("\n")
    .map((l) => {
      const hunk = /^@@ -(\d+(?:,\d+)?) \+(\d+(?:,\d+)?) @@(.*)$/.exec(l);

      if (hunk) return `@@ -${hunk[2]} +${hunk[1]} @@${hunk[3]}`;

      return l[0] === "+" ? `-${l.slice(1)}` : l[0] === "-" ? `+${l.slice(1)}` : l;
    })
    .join("\n");
}

/** Whether every non-blank line the diff adds or removes is a comment. A directive, a licence header or a generated-file marker is not, so it counts as code. */
function onlyComments(file: string, parsed: ParsedPatch, diff: string): boolean {
  const added = parsed.lines.filter((l) => l.sign === "+" && l.text.trim() !== "");
  const removed = parsed.lines.filter((l) => l.sign === "-" && l.text.trim() !== "");

  if (!added.length && !removed.length) return false;

  const addedAt = new Set(addedComments(file, diff).comments.map((c) => c.line));
  const removedAt = new Set(addedComments(file, reversed(diff)).comments.map((c) => c.line));

  return added.every((l) => addedAt.has(l.line)) && removed.every((l) => removedAt.has(l.line));
}

/** The kind of change `diff` makes to `file`. */
export function classify(file: string, diff: string): Kind {
  if (RULES.test(file)) return Kind.Rules;

  if (isDocsPath(file) || PROSE.test(file)) return Kind.Docs;

  if (MARKDOWN.test(file)) return Kind.Markdown;

  const parsed = parsePatch(diff);

  return parsed.ok && onlyComments(file, parsed.value, diff) ? Kind.Comments : Kind.Code;
}

/** Why a code change is not a proposal, for the refusal. */
export const CODE_REFUSAL = (file: string): string =>
  `${file}: this change touches code, so it is not a proposal. Only rules (CLAUDE.md, AGENTS.md, skills), docs, markdown and comment-only changes go through propose: make a code edit directly, and keep any comment in it out of the same diff.`;
