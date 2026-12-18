/**
 * The end-of-work comment step of zero-comments mode. The agent proposes a few comments; this module caps them per file,
 * numbers them for the table, and inserts exactly the chosen ones. Pure: no I/O, so the cap and the selection are tested.
 */
import { Family, familyOf, isDocsPath } from "./comment-detect";

/** Comments proposed for one file at most: a recommendation, not a documentation pass. */
export const MAX_PER_FILE = 3;

export interface Proposal {
  /** Path relative to the repo directory. */
  file: string;
  /** 1-based line of the code the comment goes above. */
  line: number;
  /** The comment text, one line, with no comment marker. */
  text: string;
  /** Why it earns its place. */
  why: string;
}

export interface Row extends Proposal {
  /** 1-based, in the order of the proposals that survive the cap. */
  id: number;
}

const MARKERS: Record<Family, (text: string) => string> = {
  [Family.Slashes]: (t) => `// ${t}`,
  [Family.Hash]: (t) => `# ${t}`,
  [Family.Html]: (t) => `<!-- ${t} -->`,
  [Family.Dashes]: (t) => `-- ${t}`,
};

/** Files in the `//` family where `//` is not a comment: CSS takes a block comment, and a Vue or Svelte file mixes syntaxes, so it takes none. */
const BLOCK_ONLY = /\.css$/i;

const MIXED = /\.(vue|svelte)$/i;

const markerFor = (file: string, family: Family, text: string): string => (BLOCK_ONLY.test(file) ? `/* ${text} */` : MARKERS[family](text));

const isUnsafePath = (file: string): boolean => !file || file.startsWith("/") || file.split("/").includes("..");

/** Why a proposal cannot be applied, or undefined when it can. */
export function problemWith(p: Proposal): string | undefined {
  if (isUnsafePath(p.file)) return `${p.file || "(no file)"}: the path must be relative to the repo`;

  if (isDocsPath(p.file)) return `${p.file}: a README or docs file takes no comment in this mode`;

  if (!familyOf(p.file) || MIXED.test(p.file)) return `${p.file}: no comment syntax known for this file type`;

  if (!Number.isInteger(p.line) || p.line < 1) return `${p.file}: line must be a whole number of at least 1`;

  if (p.text.trim() === "" || /[\r\n]/.test(p.text)) return `${p.file}:${p.line}: the comment must be one non-empty line`;

  if (p.text.includes("-->") && familyOf(p.file) === Family.Html) return `${p.file}:${p.line}: the comment cannot contain -->`;

  if (p.text.includes("*/") && BLOCK_ONLY.test(p.file)) return `${p.file}:${p.line}: the comment cannot contain */`;

  return undefined;
}

/** The numbered rows that survive the cap, and how many proposals it dropped. */
export interface Capped {
  rows: Row[];
  dropped: number;
}

/** The first `max` proposals of each file, in the order given, numbered from 1. Proposals past the cap are counted in `dropped`. */
export function rowsOf(proposals: readonly Proposal[], max = MAX_PER_FILE): Capped {
  const perFile = new Map<string, number>();

  const kept = proposals.filter((p) => {
    const n = (perFile.get(p.file) ?? 0) + 1;

    perFile.set(p.file, n);

    return n <= max;
  });

  return { rows: kept.map((p, i) => ({ ...p, id: i + 1 })), dropped: proposals.length - kept.length };
}

const cell = (s: string) => s.replace(/\|/g, "\\|");

/** The table the user chooses from. */
export const renderTable = (rows: readonly Row[]): string =>
  ["| # | file:line | comment | why |", "| - | --------- | ------- | --- |", ...rows.map((r) => `| ${r.id} | ${cell(`${r.file}:${r.line}`)} | ${cell(r.text)} | ${cell(r.why)} |`)].join("\n");

/** The rows with these ids, in table order. An id that is not in the table throws, so nothing else is applied by mistake. */
export function pick(rows: readonly Row[], chosen: readonly number[]): Row[] {
  const known = new Set(rows.map((r) => r.id));
  const unknown = chosen.filter((id) => !known.has(id));

  if (unknown.length) throw new Error(`no such comment: ${unknown.join(", ")} (the table has 1 to ${rows.length})`);

  return rows.filter((r) => chosen.includes(r.id));
}

/** `source` with each chosen row of `file` inserted as a comment line above its line, indented as that line is. Nothing else changes. */
export function insertComments(source: string, file: string, chosen: readonly Row[]): string {
  const family = familyOf(file);
  const mine = chosen.filter((r) => r.file === file);

  if (!family || !mine.length) return source;

  const lines = source.split("\n");
  const last = source.endsWith("\n") ? lines.length - 1 : lines.length;
  const beyond = mine.find((r) => r.line > last);
  const eol = source.includes("\r\n") ? "\r" : "";

  if (beyond) throw new Error(`${file}:${beyond.line}: the file has only ${last} lines`);

  if (mine.some((r) => r.line === 1) && lines[0]!.startsWith("#!")) throw new Error(`${file}:1: a comment cannot go above the shebang line`);

  const above = new Map<number, string[]>();

  for (const r of mine) {
    const indent = /^\s*/.exec(lines[r.line - 1] ?? "")?.[0] ?? "";

    above.set(r.line, [...(above.get(r.line) ?? []), indent + markerFor(file, family, r.text.trim()) + eol]);
  }

  return lines.flatMap((l, i) => [...(above.get(i + 1) ?? []), l]).join("\n");
}
