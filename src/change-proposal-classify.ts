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
export interface PatchLine {
  sign: "+" | "-" | " ";
  text: string;
  line: number;
}

/** Either a value or the reason there is none. */
export interface Failure {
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

/** The diff's one file and its lines, or the reason it cannot be used. */
export function parsePatch(diff: string): Fallible<ParsedPatch> {
  const lines: PatchLine[] = [];
  let from: string | undefined;
  let to: string | undefined;
  let inHunk = false;
  let oldNo = 0;
  let newNo = 0;
  let files = 0;

  const rows = diff.replace(/\r?\n$/, "").split("\n");

  for (const [i, raw] of rows.entries()) {
    const hunk = HUNK.exec(raw);

    if (hunk) {
      inHunk = true;
      oldNo = Number(hunk[1]);
      newNo = Number(hunk[2]);
      continue;
    }

    if (!inHunk) {
      if (raw.startsWith("diff --git ")) files++;
      else if (raw.startsWith("--- ")) from = strip(raw.slice(4));
      else if (raw.startsWith("+++ ")) to = strip(raw.slice(4));
      else if (raw !== "" && !PLAIN_HEADER.test(raw)) return bad(`unsupported line before the first hunk: ${raw.slice(0, 40)}`);

      continue;
    }

    // a second file's header: git's own line, or --- +++ @@ in a row (a removed line that starts with "-- " is never followed by both)
    if (raw.startsWith("diff --git ") || (raw.startsWith("--- ") && (rows[i + 1] ?? "").startsWith("+++ ") && HUNK.test(rows[i + 2] ?? ""))) return bad("the diff covers more than one file");

    const sign = raw[0];

    if (sign === "+") lines.push({ sign, text: raw.slice(1), line: newNo++ });
    else if (sign === "-") lines.push({ sign, text: raw.slice(1), line: oldNo++ });
    else if (sign === " " || raw === "") {
      lines.push({ sign: " ", text: raw.slice(1), line: newNo++ });
      oldNo++;
    } else if (sign !== "\\") return bad(`unexpected line in the diff: ${raw.slice(0, 40)}`);
  }

  if (files > 1) return bad("the diff covers more than one file");

  const created = from === "/dev/null";
  const file = created ? to : to === "/dev/null" ? from : to ?? from;

  if (!file || file === "/dev/null") return bad("the diff names no file: it needs --- and +++ headers");

  if (file.startsWith("/") || file.split("/").includes("..")) return bad(`${file}: the path must be inside the repo`);

  const changed = lines.filter((l) => l.sign !== " ");

  if (!changed.length) return bad("the diff changes nothing");

  const firstChanged = lines.find((l) => l.sign !== " ");
  const firstNewSide = lines.find((l) => l.sign === "+") ?? lines.find((l) => l.sign === " ");

  return { ok: true, value: { file, created, lines, firstChange: Math.max(1, firstChanged?.sign === "+" ? firstChanged.line : firstNewSide?.line ?? 1) } };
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
export function onlyComments(file: string, parsed: ParsedPatch, diff: string): boolean {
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
