/**
 * Focused diff: unified diff text in, analysis, mini diff out. Pure and deterministic, and conservative:
 * a block it cannot prove is noise is shown. The lexer is language-agnostic, so it never fails to parse.
 */

import { isDocsFile, isMirrorFile, mirrorKeys, modifiersOnly, normalizeKey, renamePairs, threadedKey, type Token } from "./focused-rules";

export enum Noise {
  Format = "format",
  Imports = "imports",
  Moved = "moved",
  Comments = "comments",
  Generated = "generated",
  Renamed = "renamed",
  Mode = "mode",
  /** A new test or story file: listed with its size, its lines are not shown. */
  Tests = "tests",
  /** The same edit, line for line, as a file shown above: listed, not repeated. */
  Repeated = "repeated",
  /** Documentation files (markdown, text): listed, not shown. Files that instruct an agent are not documentation. */
  Docs = "docs",
  /** One name changed to another, the same way at three or more places, and the old name gone from every added line. */
  Identifiers = "identifiers",
  /** The same token run added to (or removed from) three or more lines: the first is shown, the rest are hidden. */
  Threaded = "threaded",
  /** Only `export`, `readonly`, `declare` or `override` added or removed. */
  Modifiers = "modifiers",
  /** A schema or example file restating a setting that another changed file in the diff names. */
  Mirrors = "mirrors",
}

export const NOISE_KINDS: readonly string[] = Object.values(Noise);

export const isNoise = (s: string): s is Noise => NOISE_KINDS.includes(s);

interface DiffLine {
  kind: " " | "+" | "-";
  text: string;
  /** 1-based line number: in the old file for `-`, in the new file for `+` and context. */
  no: number;
}

interface Hunk {
  header: string;
  lines: DiffLine[];
}

type FileStatus = "modified" | "added" | "deleted" | "renamed";

export interface FileDiff {
  path: string;
  oldPath: string;
  status: FileStatus;
  similarity?: number;
  modeChange: boolean;
  binary: boolean;
  hunks: Hunk[];
}

/** Unchanged lines between change blocks. */
interface Context {
  context: true;
  lines: string[];
}

/** A run of removed and added lines; `noise` is set when it is not worth reading. */
export interface Change {
  context?: false;
  removed: string[];
  added: string[];
  noise?: Noise;
  /** A noise block that `hideImports` removes from every view without a trace: no marker, no count in the summary. */
  silent?: boolean;
  /** What the difftastic tokens say changed, for the cross-block kinds. Set only with facts. */
  tokens?: { removed: Token[]; added: Token[]; paired: boolean };
  /** A short detail for the marker (`count→total`). */
  note?: string;
  /** Lines the syntax-aware differ says only changed in layout, left out of `removed` and `added`. */
  layout?: number;
}

type Part = Context | Change;

interface AnalyzedHunk {
  header: string;
  parts: Part[];
}

export interface AnalyzedFile extends Omit<FileDiff, "hunks"> {
  /** Set when the whole file is noise. */
  noise?: Noise;
  /** On a file hidden as repeated: the file whose identical change is shown. */
  sameAs?: string;
  /** On the file that shows a change: the other files that carry the same one. */
  repeats?: string[];
  hunks: AnalyzedHunk[];
}

/**
 * What a syntax-aware differ (difftastic) says about one file: the 1-based lines it reports as changed on each side,
 * and, of those, the lines where every changed token is a comment. A line it does not report only changed in layout.
 */
export interface FileFacts {
  oldChanged: ReadonlySet<number>;
  newChanged: ReadonlySet<number>;
  oldComment: ReadonlySet<number>;
  newComment: ReadonlySet<number>;
  /** The changed tokens on each reported line, in order: what the cross-block kinds (renames, threaded edits, modifiers, mirrors) read. */
  oldTokens?: ReadonlyMap<number, readonly Token[]>;
  newTokens?: ReadonlyMap<number, readonly Token[]>;
}

export interface FocusOptions {
  /** Noise kinds to show anyway. */
  keep?: ReadonlySet<Noise>;
  /** Per new path, what the syntax-aware differ found; a file with no entry is judged by the lexer alone. */
  facts?: ReadonlyMap<string, FileFacts>;
  /** Globs of generated files (repo config): their changes collapse to one line. */
  generated?: readonly string[];
  /** Added or deleted files print this many lines, then a count. */
  maxWholeFileLines?: number;
  /** Unchanged lines kept either side of a change (default `CONTEXT_LINES`). */
  context?: number;
  /** Hide every import change without a trace: whole import blocks, and import lines inside a block that also changes code. */
  hideImports?: boolean;
}

/** A line from a file, safe to print: control characters (ESC could recolour or hide output) and bidi or zero-width characters replaced. A trailing CR stays until render. */
const clean = (line: string) => line.replace(/(?![\t\r])[\p{Cc}\p{Cf}]/gu, "\uFFFD");

const noCr = (line: string) => line.replace(/\r$/, "");

const HUNK_HEADER = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/;

/** Reads unified diff text (`git diff`, with or without `-M`) into files. Unknown lines are skipped. */
export function parseDiff(text: string): FileDiff[] {
  const files: FileDiff[] = [];
  const lines = text.split("\n");
  let file: FileDiff | undefined;

  for (let i = 0; i < lines.length; i++) {
    const l = lines[i]!;

    if (l.startsWith("diff --git ")) {
      file = startFile(l);
      files.push(file);
      continue;
    }

    if (!file || applyHeaderLine(file, l)) continue;
    const m = HUNK_HEADER.exec(l);

    if (!m) continue;
    const { hunk, last } = readHunk(lines, i, m);

    file.hunks.push(hunk);
    i = last;
  }

  return files;
}

/** The file a `diff --git a/x b/y` line opens. */
function startFile(l: string): FileDiff {
  const rest = l.slice("diff --git ".length);
  const at = rest.indexOf(" b/");
  const oldPath = at < 0 ? rest : rest.slice(2, at);
  const path = at < 0 ? rest : rest.slice(at + 3);

  return { path, oldPath, status: "modified", modeChange: false, binary: false, hunks: [] };
}

const HEADERS: readonly (readonly [string, (file: FileDiff, l: string) => void])[] = [
  ["new file mode", (file) => void (file.status = "added")],
  ["deleted file mode", (file) => void (file.status = "deleted")],
  [
    "rename from ",
    (file, l) => {
      file.status = "renamed";
      file.oldPath = l.slice("rename from ".length);
    },
  ],
  ["rename to ", (file, l) => void (file.path = l.slice("rename to ".length))],
  ["similarity index ", (file, l) => void (file.similarity = Number.parseInt(l.slice("similarity index ".length), 10))],
  ["old mode ", (file) => void (file.modeChange = true)],
  ["new mode ", (file) => void (file.modeChange = true)],
  ["Binary files ", (file) => void (file.binary = true)],
  ["GIT binary patch", (file) => void (file.binary = true)],
];

/** Applies a header line (mode, rename, binary, `---`, `+++`) to `file`; false when the line is none of those. */
function applyHeaderLine(file: FileDiff, l: string): boolean {
  const header = HEADERS.find(([prefix]) => l.startsWith(prefix));

  if (header) {
    header[1](file, l);

    return true;
  }

  if (file.hunks.length > 0) return false;

  if (l.startsWith("--- ")) {
    if (l !== "--- /dev/null") file.oldPath = l.slice(l.startsWith("--- a/") ? 6 : 4);

    return true;
  }

  if (!l.startsWith("+++ ")) return false;
  file.path = l === "+++ /dev/null" ? file.oldPath : l.slice(l.startsWith("+++ b/") ? 6 : 4);

  return true;
}

interface ReadHunk {
  hunk: Hunk;
  last: number;
}

/** The hunk whose header is `lines[at]`, and the index of its last line (a trailing `\ No newline` marker included). */
function readHunk(lines: readonly string[], at: number, m: RegExpExecArray): ReadHunk {
  let oldLeft = m[2] === undefined ? 1 : Number(m[2]);
  let newLeft = m[4] === undefined ? 1 : Number(m[4]);
  let oldNo = Number(m[1]);
  let newNo = Number(m[3]);
  const hunk: Hunk = { header: lines[at]!, lines: [] };
  let i = at;

  while ((oldLeft > 0 || newLeft > 0) && i + 1 < lines.length) {
    const b = lines[i + 1]!;
    const k = b === "" ? " " : b[0];

    if (k === " ") {
      oldLeft--;
      newLeft--;
      hunk.lines.push({ kind: " ", text: clean(b.slice(1)), no: newNo });
      oldNo++;
      newNo++;
    } else if (k === "-") {
      oldLeft--;
      hunk.lines.push({ kind: "-", text: clean(b.slice(1)), no: oldNo++ });
    } else if (k === "+") {
      newLeft--;
      hunk.lines.push({ kind: "+", text: clean(b.slice(1)), no: newNo++ });
    } else if (k !== "\\") break;

    i++;
  }

  if (lines[i + 1]?.startsWith("\\")) i++;

  return { hunk, last: i };
}

interface Lang {
  /** A trimmed line that is only a comment. */
  comment: RegExp;
  /** Import statements; the lines of a change that match nothing else are not imports. */
  imports?: RegExp;
  /** The line before a member list inside a multi-line import. */
  opener?: RegExp;
  /** Leading indentation is meaning here, so it stays in the comparison. */
  indent?: boolean;
  /** 'x' and "x" are the same string. */
  quotes?: boolean;
  /** A trailing `;` is optional. */
  semicolons?: boolean;
  /** C-style block comments, whose continuation lines start with `*`. */
  block?: boolean;
}

const NEVER = /(?!)/;
const SLASH_COMMENT = /^(\/\/|\/\*|\*\/)/;

const JS: Lang = {
  comment: SLASH_COMMENT,
  block: true,
  quotes: true,
  semicolons: true,
  imports:
    /^\s*(?:import\s+(?:type\s+)?(?:[^;'"]*?\sfrom\s*)?['"][^'"]+['"]|export\s+(?:type\s+)?(?:\*|\{[^}]*\})(?:\s+as\s+\w+)?\s+from\s*['"][^'"]+['"]|(?:const|let|var)\s+[^=;]+=\s*require\(\s*['"][^'"]+['"]\s*\))\s*;?\s*$/gm,
  opener: /^(?:import|export)\s+(?:type\s+)?(?:[\w$]+\s*,\s*)?\{$/,
};

const PY: Lang = {
  comment: /^#/,
  imports: /^\s*(?:from\s+[\w.]+\s+import\s+(?:\([^)]*\)|[^\n(]+)|import\s+[^\n]+)\s*$/gm,
  opener: /^from\s+\S+\s+import\s*\($/,
  indent: true,
  quotes: true,
};

const RUST: Lang = {
  comment: /^\/\//,
  imports: /^\s*(?:pub(?:\([^)]*\))?\s+)?(?:use\s+[^;]+;|extern\s+crate\s+[^;]+;)\s*$/gm,
  opener: /^(?:pub(?:\([^)]*\))?\s+)?use\s+[\w:]*\{$/,
};

const GO: Lang = {
  comment: /^\/\//,
  imports: /^\s*import\s*(?:\([^)]*\)|(?:[\w.]+\s+)?"[^"]+")\s*$/gm,
  opener: /^import\s*\($/,
};

const JVM: Lang = { comment: SLASH_COMMENT, block: true, imports: /^\s*(?:import|using|package)\s+[^\n;]+;?\s*$/gm };
const C: Lang = { comment: SLASH_COMMENT, block: true, imports: /^\s*#\s*(?:include|import)\s+[<"][^>"]+[>"]\s*$/gm };
const HASH: Lang = { comment: /^#/ };
const HASH_INDENT: Lang = { comment: /^#/, indent: true };
const PLAIN: Lang = { comment: NEVER };

/** Unknown files: whitespace at the start of a line may matter, nothing is a comment. */
const UNKNOWN: Lang = { comment: NEVER, indent: true };

const LANGS = new Map<string, Lang>(Object.entries({
  ts: JS, tsx: JS, js: JS, jsx: JS, mjs: JS, cjs: JS, mts: JS, cts: JS,
  py: PY, rs: RUST, go: GO,
  java: JVM, kt: JVM, kts: JVM, scala: JVM, swift: JVM, dart: JVM, cs: JVM,
  c: C, h: C, cc: C, cpp: C, hpp: C,
  sh: HASH, bash: HASH, rb: HASH, nix: HASH, toml: HASH,
  yml: HASH_INDENT, yaml: HASH_INDENT,
  json: PLAIN, css: PLAIN, scss: PLAIN,
} satisfies Record<string, Lang>));

const langOf = (path: string): Lang => LANGS.get(path.slice(path.lastIndexOf(".") + 1).toLowerCase()) ?? UNKNOWN;

const GENERATED = [
  /\.min\.(js|css)$/,
  /\.(pb\.go|generated\.\w+)$/,
  /(^|\/)(dist|__generated__)\//,
];

/** Dependency lockfiles by name: package managers that do not end theirs in `.lock`. */
const LOCKFILES = new Set([
  "package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml", "bun.lockb", "go.sum", "gradle.lockfile", "packages.lock.json",
  "package.resolved", "cabal.project.freeze", "pubspec.lock", ".terraform.lock.hcl", "podfile.lock", "deno.lock", "mix.lock",
]);

/** A dependency lockfile: any `*.lock` (yarn, Cargo, Gemfile, poetry, uv, flake, bun, composer, Pipfile...) or a known name. */
const isLockfile = (path: string) => {
  const base = path.slice(path.lastIndexOf("/") + 1).toLowerCase();

  return base.endsWith(".lock") || LOCKFILES.has(base);
};

/** An unchanged line in the first lines of a file that says so. A line the diff adds proves nothing: its author could write it. */
const GENERATED_HEADER = /@generated|\bDO NOT EDIT\b|\bauto-?generated\b|\bgenerated (?:by|file|code)\b/i;
const HEADER_LINES = 10;

const hasGeneratedHeader = (file: FileDiff) => file.hunks.some((h) => h.lines.some((l) => l.kind === " " && l.no <= HEADER_LINES && GENERATED_HEADER.test(l.text)));

const isGenerated = (file: FileDiff, globs: readonly Bun.Glob[]) =>
  isLockfile(file.path) || GENERATED.some((re) => re.test(file.path)) || globs.some((g) => g.match(file.path)) || hasGeneratedHeader(file);

const TESTS = [
  /(^|\/)(__tests__|tests?|specs?|e2e)\//,
  /\.(test|spec|stories)\.[\w]+$/,
  /[_-]tests?\.[\w]+$/,
  /(^|\/)test_[^/]+\.py$/,
  /Tests?\.(kt|java|cs|swift)$/,
];

const isTestFile = (path: string) => TESTS.some((re) => re.test(path));

const TOKEN = /"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|`(?:[^`\\]|\\.)*`|[A-Za-z_$][\w$]*|\d[\w.]*|[-+*/%=!<>&|^~?.:]{2,3}|\S/g;
const CLOSERS = new Set([")", "]", "}"]);

/** 'x' and "x" are the same token when neither needs an escape. */
const unquote = (t: string, on: boolean) => (on && t[0] === "'" && !t.includes('"') && !t.includes("\\") ? `"${t.slice(1, -1)}"` : t);

interface Style {
  indent: boolean;
  quotes: boolean;
  semicolons: boolean;
}

const styleOf = (lang: Lang, semicolons = true): Style => ({ indent: !!lang.indent, quotes: !!lang.quotes, semicolons: semicolons && !!lang.semicolons });

/** What a formatter cannot change: tokens without `;`, trailing commas, whitespace and quote style. */
function tokens(lines: readonly string[], style: Style): string[] {
  const all: string[] = [];

  for (const line of lines) {
    if (style.indent && line.trim()) all.push(`⇥${line.length - line.trimStart().length}`);

    for (const m of line.matchAll(TOKEN)) all.push(unquote(m[0], style.quotes));
  }

  const nextReal = (from: number) => {
    let j = from;

    while (j < all.length && all[j]!.startsWith("⇥")) j++;

    return all[j];
  };

  return all.filter((t, i) => {
    if (t === ";" && style.semicolons) return false;

    if (t !== ",") return true;

    const next = nextReal(i + 1);

    return !(next === undefined || CLOSERS.has(next));
  });
}

const COMMENT_OPENER = /\/\/|\/\*|#|--/;
const JUMP = /\b(?:return|throw|break|continue|yield)\s*$/;

/**
 * True when only layout changed. Joining lines can change meaning (onto a line comment, after `return`) and
 * `;` is optional only line for line, so a block whose line count changed with either at stake is signal.
 */
/** A line starting like this continues the line before it unless that line ends in `;`. */
const CONTINUES = /^\s*(?:[([`+\-/*.]|(?:if|while|for|else|do)\b)/;

function formatOnly(removed: readonly string[], added: readonly string[], next: string, lang: Lang): boolean {
  const sameLines = removed.length === added.length;
  const crlf = (ls: readonly string[]) => ls.some((l) => l.endsWith("\r"));

  if (crlf(removed) !== crlf(added)) return false;

  if (!sameLines && [...removed, ...added].some((l) => COMMENT_OPENER.test(l) || JUMP.test(l))) return false;

  const style = styleOf(lang, sameLines && ![...removed, ...added, next].some((l) => CONTINUES.test(l)));
  const x = tokens(removed, style);
  const y = tokens(added, style);

  return x.length === y.length && x.every((t, i) => t === y[i]);
}

const nonBlank = (lines: readonly string[]) => lines.filter((l) => l.trim());

const MEMBER = /^(?:[\w$]+(?:\s+as\s+[\w$]+)?|type\s+[\w$]+|"[^"]+"|[\w.]+\s+"[^"]+"),?$/;

/** True when every line of a change is an import statement, or a member inside an import's braces. */
function onlyImports(lines: readonly string[], before: readonly string[], lang: Lang): boolean {
  const real = nonBlank(lines);

  if (!real.length || !lang.imports) return false;

  if (real.join("\n").replace(lang.imports, "").trim() === "") return true;

  return !!lang.opener && real.every((l) => MEMBER.test(l.trim())) && insideImportBraces(before, lang);
}

/** True when the lines before sit inside an import's braces: members back to an opener. */
function insideImportBraces(before: readonly string[], lang: Lang): boolean {
  if (!lang.opener) return false;

  for (let i = before.length - 1; i >= 0; i--) {
    const t = before[i]!.trim();

    if (lang.opener.test(t)) return true;

    if (!MEMBER.test(t)) return false;
  }

  return false;
}

/** Indexes of the lines that are import statements (or members inside an import's braces, given `before`). */
function importLines(lines: readonly string[], before: readonly string[], lang: Lang): Set<number> {
  const found = new Set<number>();

  if (!lang.imports) return found;

  const starts: number[] = [];
  let at = 0;

  for (const l of lines) {
    starts.push(at);
    at += l.length + 1;
  }

  let row = 0;

  for (const m of lines.join("\n").matchAll(lang.imports)) {
    while (row + 1 < starts.length && starts[row + 1]! <= m.index) row++;

    // the pattern may match a blank prefix; start at the first non-blank row of the match
    const rows = m[0].split("\n");
    const first = rows.findIndex((r) => r.trim());

    for (let n = first; n >= 0 && n < rows.length; n++) if (rows[n]!.trim()) found.add(row + n);
  }

  if (lang.opener && insideImportBraces(before, lang)) {
    for (let i = 0; i < lines.length && MEMBER.test(lines[i]!.trim()); i++) found.add(i);
  }

  return found;
}

/** The module an import line names, else the line itself; used to say what an imports change added. */
export function importTarget(line: string): string {
  const quoted = /['"<]([^'">]+)['">]/.exec(line);

  if (quoted) return quoted[1]!;

  const word = /\b(?:from|import|use|using|include)\s+([\w.:]+)/.exec(line);

  return word ? word[1]! : line.trim().replace(/,$/, "");
}

const lineKey = (line: string, lang: Lang) => tokens([line], styleOf(lang)).join(" ");

/** A line must be at least this long, normalised, to count as moved: `}` and `return;` appear everywhere. */
const MOVED_MIN_KEY = 16;

/** A move hides only a run of this many such lines: one relocated guard clause must stay visible. */
const MOVED_MIN_LINES = 3;

type Pool = Map<string, number>;

function bump<K>(m: Map<K, number>, k: K) {
  m.set(k, (m.get(k) ?? 0) + 1);
}

/** What analysing a hunk needs to know about its file. */
interface HunkEnv {
  file: FileDiff;
  lang: Lang;
  removedPool: Pool;
  addedPool: Pool;
  keep: ReadonlySet<Noise>;
  facts: FileFacts | undefined;
  hideImports: boolean;
}

/** The removed and added lines of one change block. */
interface Sides {
  removed: readonly DiffLine[];
  added: readonly DiffLine[];
}

const textsOf = (ls: readonly DiffLine[]) => ls.map((l) => l.text);

function analyzeHunk(hunk: Hunk, env: HunkEnv): AnalyzedHunk {
  const parts: Part[] = [];
  const seen: string[] = []; // the new-side lines before the current part, for imports inside braces
  const lines = hunk.lines;
  let i = 0;

  while (i < lines.length) {
    const context = lines[i]!.kind === " ";
    const start = i;

    while (i < lines.length && (lines[i]!.kind === " ") === context) i++;
    const run = lines.slice(start, i);

    if (context) {
      parts.push({ context: true, lines: textsOf(run) });
      seen.push(...textsOf(run));
      continue;
    }

    const sides: Sides = { removed: run.filter((l) => l.kind === "-"), added: run.filter((l) => l.kind !== "-") };

    parts.push(analyzeChange(sides, lines[i]?.text ?? "", seen, env));
    seen.push(...textsOf(sides.added));
  }

  return { header: hunk.header, parts };
}

/** The verdict on one change block: format, imports, moved, comments (or what the syntax-aware differ says), else undefined. */
function noiseOf(sides: Sides, next: string, seen: readonly string[], env: HunkEnv): Noise | undefined {
  const { facts } = env;

  return (facts && factsVerdict(facts, sides.removed, sides.added)) ?? classify(textsOf(sides.removed), textsOf(sides.added), next, seen, env);
}

const tokensFor = (facts: FileFacts, sides: Sides, paired: boolean) => ({
  removed: sides.removed.flatMap((l) => facts.oldTokens?.get(l.no) ?? []),
  added: sides.added.flatMap((l) => facts.newTokens?.get(l.no) ?? []),
  paired,
});

/** Adds difftastic's tokens to a change block; a block of nothing but modifiers is noise. */
function tokenNoise(change: Change, noise: Noise | undefined, sides: Sides, facts: FileFacts): Noise | undefined {
  const tokens = tokensFor(facts, sides, sides.removed.length > 0 && sides.added.length > 0);

  change.tokens = tokens;

  return !noise && modifiersOnly(tokens.removed, tokens.added) ? Noise.Modifiers : noise;
}

function analyzeChange(sides: Sides, next: string, seen: readonly string[], env: HunkEnv): Change {
  const { file, lang, keep, facts } = env;
  const change: Change = { removed: textsOf(sides.removed), added: textsOf(sides.added) };

  // a whole file added or deleted is outlined, never judged block by block
  if (file.status === "added" || file.status === "deleted") return change;
  let noise = noiseOf(sides, next, seen, env);

  if (facts?.oldTokens && facts.newTokens) noise = tokenNoise(change, noise, sides, facts);

  if (env.hideImports && lang.imports && hideImportLines(change, noise, sides, seen, env)) return change;

  if (noise && !keep.has(noise)) change.noise = noise;
  else if (!noise && facts) trimLayout(change, sides.removed, sides.added, facts);

  return change;
}

/** Hides the import lines of a change block; true when the block is settled (silent, or trimmed to what is not an import). */
function hideImportLines(change: Change, noise: Noise | undefined, sides: Sides, seen: readonly string[], env: HunkEnv): boolean {
  const removedImports = importLines(change.removed, seen, env.lang);
  const addedImports = importLines(change.added, seen, env.lang);

  if (noise !== Noise.Imports && (noise !== undefined || !(removedImports.size || addedImports.size))) return false;

  // keep only what is not an import; with nothing left the whole block is silent
  const rest = { removed: sides.removed.filter((_, n) => !removedImports.has(n)), added: sides.added.filter((_, n) => !addedImports.has(n)) };

  if (!nonBlank(textsOf([...rest.removed, ...rest.added])).length) {
    change.noise = Noise.Imports;
    change.silent = true;

    return true;
  }

  if (noise !== undefined) return false;
  change.removed = textsOf(rest.removed);
  change.added = textsOf(rest.added);

  if (env.facts) trimLayout(change, rest.removed, rest.added, env.facts);

  // the tokens follow the lines that stay, so the cross-block rules never see an import
  if (change.tokens && env.facts) change.tokens = tokensFor(env.facts, rest, sides.removed.length > 0 && sides.added.length > 0);

  return true;
}

const STAR_LINE = /^\*(\s|$)/;

/** Comments that act on tools or the runtime: not prose. */
const DIRECTIVE = /^(?:#!|\/\/\s*(?:go:|#|@ts-|eslint|prettier|nolint|nosec|biome|istanbul)|\/\*\s*(?:eslint|prettier|istanbul|webpack)|#\s*(?:type:|noqa|pragma|nosec|shellcheck|pylint|pyright|mypy|fmt:|isort:))/;

/** True when the line is nothing but comment: no code after a closing star-slash or before an opener. */
function commentOnly(line: string, lang: Lang): boolean {
  let t = line.trim();

  if (DIRECTIVE.test(t)) return false;

  if (lang.block) {
    if (t.startsWith("*/")) t = t.slice(2).trim();

    t = t.replace(/\/\*.*?\*\//g, " ").trim();

    const open = t.indexOf("/*");

    if (open >= 0) t = t.slice(0, open).trim();
  }

  return t === "" || (lang.comment.test(t) && !t.startsWith("/*") && !t.startsWith("*/"));
}

/** True when `before` leaves a block comment open. */
function inBlockComment(before: readonly string[]): boolean {
  let open = false;

  for (const l of before) {
    const a = l.lastIndexOf("/*");
    const b = l.lastIndexOf("*/");

    if (a > b) open = true;
    else if (b > a) open = false;
  }

  return open;
}

/** True when every line is a comment and each `/*` closes inside the block; `*` lines count only inside a comment. */
function onlyComments(real: readonly string[], before: readonly string[], lang: Lang): boolean {
  if (!real.length) return false;

  const opens = real.filter((l) => l.includes("/*")).length;
  const closes = real.filter((l) => l.includes("*/")).length;

  if (lang.block && opens !== closes) return false;

  const starOk = !!lang.block && (inBlockComment(before) || real.some((l) => l.trim().startsWith("/*")));

  return real.every((l) => (starOk && STAR_LINE.test(l.trim()) && !DIRECTIVE.test(l.trim())) || (lang.comment.test(l.trim()) && commentOnly(l, lang)));
}

/** Drops from a signal block the lines the syntax-aware differ did not report: they only changed in layout. */
function trimLayout(change: Change, removed: readonly DiffLine[], added: readonly DiffLine[], facts: FileFacts) {
  const keepRemoved = removed.filter((l) => facts.oldChanged.has(l.no));
  const keepAdded = added.filter((l) => facts.newChanged.has(l.no));
  const dropped = removed.length - keepRemoved.length + (added.length - keepAdded.length);

  if (!dropped || (!keepRemoved.length && !keepAdded.length)) return;

  change.removed = keepRemoved.map((l) => l.text);
  change.added = keepAdded.map((l) => l.text);
  change.layout = dropped;
}

/**
 * The syntax-aware differ's verdict on a block: no line of it reported as changed means only layout moved,
 * and changed lines that are all comments (and not tool directives) are a comment edit. Else undefined.
 */
function factsVerdict(facts: FileFacts, removed: readonly DiffLine[], added: readonly DiffLine[]): Noise | undefined {
  const changedRemoved = removed.filter((l) => facts.oldChanged.has(l.no));
  const changedAdded = added.filter((l) => facts.newChanged.has(l.no));

  if (!changedRemoved.length && !changedAdded.length) return Noise.Format;

  const comments = changedRemoved.every((l) => facts.oldComment.has(l.no)) && changedAdded.every((l) => facts.newComment.has(l.no));

  if (comments && ![...changedRemoved, ...changedAdded].some((l) => DIRECTIVE.test(l.text.trim()))) return Noise.Comments;
}

/** With `lexComments` off the syntax-aware differ owns the comment call, so the lexer's guess at it is skipped. */
function classify(removed: string[], added: string[], next: string, before: readonly string[], env: HunkEnv): Noise | undefined {
  const { lang, removedPool, addedPool } = env;

  if (formatOnly(removed, added, next, lang)) return Noise.Format;

  if (onlyImports([...removed, ...added], before, lang)) return Noise.Imports;

  // every non-blank line must keep its count across the file, so a short changed line is never hidden with a moved one
  const keys = nonBlank([...removed, ...added]).map((l) => lineKey(l, lang));
  const moved = keys.length > 0 && keys.every((k) => (removedPool.get(k) ?? 0) === (addedPool.get(k) ?? 0));

  if (moved && keys.filter((k) => k.length >= MOVED_MIN_KEY).length >= MOVED_MIN_LINES) return Noise.Moved;

  if (!env.facts && onlyComments(nonBlank([...removed, ...added]), before, lang)) return Noise.Comments;
}

/** Tags the noise in each file. Whole-file noise first (generated, rename, mode), then block by block. */
export function analyze(files: FileDiff[], options: FocusOptions = {}): AnalyzedFile[] {
  const keep = options.keep ?? new Set<Noise>();
  const globs = (options.generated ?? []).map((g) => new Bun.Glob(g));

  return groupRepeats(crossBlock(analyzeFiles(files, options, keep, globs), keep), keep);
}


type TokenChange = Change & { tokens: NonNullable<Change["tokens"]> };

/** Signal blocks that carry difftastic tokens. */
function tokenBlocks(files: readonly AnalyzedFile[]): TokenChange[] {
  return files.flatMap((f) => (f.noise || f.status !== "modified" ? [] : changes(f).filter((c): c is TokenChange => isSignal(c) && !!c.tokens)));
}

const RENAME_MIN_USES = 3;
const THREADED_MIN = 3;

/** Marks a block as noise unless the user asked to keep that kind. */
function hideBlock(c: Change, kind: Noise, note: string, keep: ReadonlySet<Noise>) {
  if (keep.has(kind)) return;

  c.noise = kind;
  c.note = note;
}

/** Marks the kinds that need the whole diff to be proven, from difftastic's changed tokens. */
function crossBlock(files: AnalyzedFile[], keep: ReadonlySet<Noise>): AnalyzedFile[] {
  const blocks = tokenBlocks(files);

  if (!blocks.length) return files;

  hideRenames(blocks, keep);
  hideThreaded(blocks, keep);
  hideMirrors(files, keep);

  return files;
}

/** One name changed to another, the same way at enough places, and the old name gone from every added line. */
function hideRenames(blocks: readonly TokenChange[], keep: ReadonlySet<Noise>) {
  const addedText = new Set(blocks.flatMap((c) => c.tokens.added.map((t) => t.text)));
  const removedText = new Set(blocks.flatMap((c) => c.tokens.removed.map((t) => t.text)));
  const uses = new Map<string, number>();
  const target = new Map<string, Set<string>>();
  const source = new Map<string, Set<string>>();
  const pairsOf = new Map<TokenChange, Map<string, string>>();

  for (const c of blocks) {
    const pairs = renamePairs(c.tokens.removed, c.tokens.added);

    if (!pairs) continue;

    pairsOf.set(c, pairs);

    for (const t of c.tokens.removed) uses.set(t.text, (uses.get(t.text) ?? 0) + 1);

    for (const [from, to] of pairs) {
      target.set(from, (target.get(from) ?? new Set()).add(to));
      source.set(to, (source.get(to) ?? new Set()).add(from));
    }
  }

  const valid = (from: string, to: string) => target.get(from)?.size === 1 && source.get(to)?.size === 1 && !addedText.has(from) && !removedText.has(to) && (uses.get(from) ?? 0) >= RENAME_MIN_USES;

  for (const [c, pairs] of pairsOf) {
    if ([...pairs].every(([from, to]) => valid(from, to))) hideBlock(c, Noise.Identifiers, [...pairs].map(([from, to]) => `${from}\u2192${to}`).join(" "), keep);
  }
}

/** The same token run added to or removed from enough blocks: the first is shown, the rest are hidden. */
function hideThreaded(blocks: readonly TokenChange[], keep: ReadonlySet<Noise>) {
  const threaded = new Map<string, Change[]>();

  for (const c of blocks) {
    if (c.noise) continue;

    const key = threadedKey(c.tokens.removed, c.tokens.added, c.tokens.paired);

    if (key) threaded.set(key, [...(threaded.get(key) ?? []), c]);
  }

  for (const [key, group] of threaded) {
    if (group.length >= THREADED_MIN) for (const c of group.slice(1)) hideBlock(c, Noise.Threaded, `${key} (as above)`, keep);
  }
}

/** A schema or example file restating a setting that another changed file names. */
function hideMirrors(files: readonly AnalyzedFile[], keep: ReadonlySet<Noise>) {
  const elsewhere = new Set(files.flatMap((f) => (f.noise || isMirrorFile(f.path) ? [] : changes(f).flatMap((c) => (c.tokens ? [...c.tokens.removed, ...c.tokens.added].map((t) => normalizeKey(t.text)) : [])))));

  for (const f of files) {
    if (f.noise || !isMirrorFile(f.path)) continue;

    for (const c of changes(f)) {
      const keys = c.tokens && !c.noise ? mirrorKeys([...c.tokens.removed, ...c.tokens.added]) : undefined;

      if (keys?.every((k) => k.length >= 3 && elsewhere.has(k))) hideBlock(c, Noise.Mirrors, keys.slice(0, 3).join(" "), keep);
    }
  }
}

/** Files that carry the same edit, line for line, as a file above show it once; this many make a group. */
const MIN_REPEATS = 3;

/** The edit a modified file carries, as text; undefined when it has none worth comparing. */
function signature(f: AnalyzedFile): string | undefined {
  if (f.noise || f.status !== "modified" || f.binary || f.modeChange) return undefined;

  const sig = changes(f)
    .flatMap((c) => (isSignal(c) ? [JSON.stringify([c.removed.map((l) => l.trim()), c.added.map((l) => l.trim())])] : []))
    .join("|");

  return sig || undefined;
}

function groupRepeats(files: AnalyzedFile[], keep: ReadonlySet<Noise>): AnalyzedFile[] {
  if (keep.has(Noise.Repeated)) return files;

  const groups = new Map<string, AnalyzedFile[]>();

  for (const f of files) {
    const sig = signature(f);

    if (sig !== undefined) groups.set(sig, [...(groups.get(sig) ?? []), f]);
  }

  const first = new Map<AnalyzedFile, AnalyzedFile[]>();
  const rest = new Map<AnalyzedFile, AnalyzedFile>();

  for (const g of groups.values()) {
    if (g.length < MIN_REPEATS) continue;

    first.set(g[0]!, g.slice(1));

    for (const f of g.slice(1)) rest.set(f, g[0]!);
  }

  return files.map((f) => {
    const head = rest.get(f);

    if (head) return { ...f, noise: Noise.Repeated, sameAs: head.path };

    const others = first.get(f);

    return others ? { ...f, repeats: others.map((o) => o.path) } : f;
  });
}

/** Whole-file noise that needs no look at the hunks: generated files, new test files and documentation. */
const WHOLE_FILE_NOISE: readonly { kind: Noise; applies: (file: FileDiff, globs: readonly Bun.Glob[]) => boolean }[] = [
  { kind: Noise.Generated, applies: (file, globs) => !file.binary && isGenerated(file, globs) },
  { kind: Noise.Tests, applies: (file) => file.status === "added" && !file.binary && isTestFile(file.path) },
  { kind: Noise.Docs, applies: (file) => !file.binary && isDocsFile(file.path) },
];

/** A file with no hunks that is noise anyway: a pure rename, or a mode change. */
function hunklessNoise(file: FileDiff): Noise | undefined {
  if (file.hunks.length || file.binary) return undefined;

  if (file.status === "renamed" && !file.modeChange) return Noise.Renamed;

  return file.modeChange ? Noise.Mode : undefined;
}

interface Pools {
  removedPool: Pool;
  addedPool: Pool;
}

/** How often each non-blank changed line occurs on each side of the file: a line that occurs equally often on both sides only moved. */
function poolsOf(file: FileDiff, lang: Lang): Pools {
  const removedPool: Pool = new Map();
  const addedPool: Pool = new Map();

  for (const h of file.hunks) {
    for (const l of h.lines) if (l.kind !== " " && l.text.trim()) bump(l.kind === "-" ? removedPool : addedPool, lineKey(l.text, lang));
  }

  return { removedPool, addedPool };
}

function analyzeFiles(files: FileDiff[], options: FocusOptions, keep: ReadonlySet<Noise>, globs: readonly Bun.Glob[]): AnalyzedFile[] {
  return files.map((file): AnalyzedFile => {
    const lang = langOf(file.path);
    const unlessKept = (kind: Noise) => (keep.has(kind) ? undefined : kind);
    const noHunks: AnalyzedHunk[] = [];
    const base = { ...file, hunks: noHunks };
    const whole = WHOLE_FILE_NOISE.find((w) => w.applies(file, globs));

    if (whole) {
      const env: HunkEnv = { file, lang, removedPool: new Map(), addedPool: new Map(), keep, facts: undefined, hideImports: false };

      return { ...base, noise: unlessKept(whole.kind), hunks: file.hunks.map((h) => analyzeHunk(h, env)) };
    }

    const bare = hunklessNoise(file);

    if (bare) return { ...base, noise: unlessKept(bare) };
    const env: HunkEnv = { file, lang, ...poolsOf(file, lang), keep, facts: options.facts?.get(file.path), hideImports: !!options.hideImports };

    return { ...base, hunks: file.hunks.map((h) => analyzeHunk(h, env)) };
  });
}



const DIM = "\x1b[2m";
const BOLD = "\x1b[1m";
const RED = "\x1b[31m";
const GREEN = "\x1b[32m";
const CYAN = "\x1b[36m";
const RESET = "\x1b[0m";

const CONTEXT_LINES = 2;
const MAX_TARGETS = 4;
const MAX_WHOLE_FILE_LINES = 20;

export const changes = (file: AnalyzedFile): Change[] => file.hunks.flatMap((h) => h.parts.filter((p): p is Change => !p.context));

const isSignal = (c: Change) => !c.noise;

/** A file prints in full when it is not noise and has a signal change, or has nothing line-based to say (binary, empty add). */
export const showsFile = (f: AnalyzedFile) => !f.noise && (f.binary || changes(f).some(isSignal) || !f.hunks.length);

export const countChangedLines = (cs: Change[]) => ({ added: cs.reduce((n, c) => n + c.added.length, 0), removed: cs.reduce((n, c) => n + c.removed.length, 0) });

/** `⋯ imports +zod −lodash`: what a hidden block was, short enough to scan. */
function marker(c: Change, kind: Noise): string {

  if (kind === Noise.Imports) {
    const gone = new Set(c.removed.filter((l) => l.trim()).map(importTarget));
    const came = new Set(c.added.filter((l) => l.trim()).map(importTarget));
    const net = [...came.difference(gone).keys().map((t) => `+${t}`), ...gone.difference(came).keys().map((t) => `−${t}`)];

    if (!net.length) return `⋯ ${kind} reordered`;

    const shown = net.slice(0, MAX_TARGETS).join(" ");

    return `⋯ ${kind} ${shown}${net.length > MAX_TARGETS ? ` +${net.length - MAX_TARGETS} more` : ""}`;
  }

  return `⋯ ${kind}${c.note ? ` ${c.note}` : ""} +${c.added.length} −${c.removed.length}`;
}

/** The context lines of `parts[i]` worth showing: `context` either side of a change, none at the ends of the hunk. */
function keptContext(parts: readonly Part[], i: number, context: number): string[] {
  const p = parts[i];

  if (!p?.context) return [];
  const head = i > 0 ? p.lines.slice(0, context) : [];
  const tail = i < parts.length - 1 ? p.lines.slice(Math.max(head.length, p.lines.length - context)) : [];

  return [...head, ...tail];
}

function renderHunk(hunk: AnalyzedHunk, context = CONTEXT_LINES): string[] {
  const out = [`${DIM}${hunk.header}${RESET}`];
  const { parts } = hunk;

  parts.forEach((p, i) => {
    if (p.context) {
      for (const l of keptContext(parts, i, context)) out.push(` ${noCr(l)}`);
    } else if (p.silent) {
      return;
    } else if (p.noise) {
      out.push(`${DIM} ${marker(p, p.noise)}${RESET}`);
    } else {
      for (const l of p.removed) out.push(`${RED}-${noCr(l)}${RESET}`);

      for (const l of p.added) out.push(`${GREEN}+${noCr(l)}${RESET}`);

      if (p.layout) out.push(`${DIM} ⋯ ${Noise.Format} ${p.layout} more line${p.layout === 1 ? "" : "s"} re-indented or reflowed${RESET}`);
    }
  });

  return out;
}

const indentOf = (line: string) => line.length - line.trimStart().length;

const CLOSERS_ONLY = /^[)\]}>,;\s]+$/;

/**
 * A whole file in at most `max` lines: the top two nesting levels, without imports, comments, closers or blank
 * lines (declarations, class members, test titles, top keys). A file that fits is returned as is.
 */
function outline(lines: readonly string[], lang: Lang, max: number): string[] {
  if (lines.length <= max) return [...lines];

  const imported = new Set<number>();

  if (lang.imports) {
    const text = lines.join("\n");
    const starts: number[] = [];
    let at = 0;

    for (const l of lines) {
      starts.push(at);
      at += l.length + 1;
    }

    let row = 0;

    for (const m of text.matchAll(lang.imports)) {
      while (row + 1 < starts.length && starts[row + 1]! <= m.index) row++;

      for (let n = row; n < row + m[0].split("\n").length; n++) imported.add(n);
    }
  }

  const unit = Math.min(...lines.flatMap((l) => (l.trim() && indentOf(l) > 0 ? [indentOf(l)] : [])));
  const level = (l: string) => (Number.isFinite(unit) ? Math.floor(indentOf(l) / unit) : 0);

  const isComment = (t: string) => lang.comment.test(t) || (!!lang.block && STAR_LINE.test(t));

  const kept = lines.filter((l, i) => l.trim() && !imported.has(i) && level(l) <= 1 && !CLOSERS_ONLY.test(l) && !isComment(l.trim()));

  return (kept.length ? kept : lines).slice(0, max);
}

const countKinds = (cs: Iterable<Change>) => {
  const kinds = new Map<Noise, number>();

  for (const c of cs) if (c.noise && !c.silent) bump(kinds, c.noise);

  return kinds;
};

const fileName = (f: AnalyzedFile) => (f.status === "renamed" ? `${f.oldPath} \u2192 ${f.path}` : f.path);

const tally = (kinds: Map<Noise, number>) => [...kinds].map(([k, n]) => `${k} ${n}`).join(" · ");

/** The mini diff: files with real changes first, then one line per file that was all noise. */
/** What the file loop of `renderFocused` builds up. */
interface Rendered {
  hidden: Map<Noise, number>;
  body: string[];
  collapsed: string[];
  shownFiles: number;
  shownChanges: number;
}

/** The lines a hunk list prints for a file that has signal: the hunks with a signal block, and one line for the noise of the others. */
function hunkLines(f: AnalyzedFile, context: number | undefined): string[] {
  const out: string[] = [];
  const quiet = new Map<Noise, number>();

  for (const h of f.hunks) {
    if (hasSignal(h)) out.push(...renderHunk(h, context));
    else countQuiet(h, quiet);
  }

  if (quiet.size) out.push(`${DIM} ⋯ also hidden: ${tally(quiet)}${RESET}`);

  return out;
}

const hasSignal = (h: AnalyzedHunk) => h.parts.some((p) => !p.context && isSignal(p));

/** Counts the noise blocks of a hunk that has no signal, by kind. */
function countQuiet(h: AnalyzedHunk, quiet: Map<Noise, number>) {
  for (const p of h.parts) if (!p.context && p.noise && !p.silent) bump(quiet, p.noise);
}

/** An added or deleted file, outlined down one side. */
function wholeFileLines(f: AnalyzedFile, cs: readonly Change[], maxWhole: number): string[] {
  const sign = f.status === "added" ? "+" : "-";
  const color = f.status === "added" ? GREEN : RED;
  const lines = cs.flatMap((c) => (f.status === "added" ? c.added : c.removed));
  const outlined = outline(lines, langOf(f.path), maxWhole);
  const out = outlined.map((l) => `${color}${sign}${noCr(l)}${RESET}`);

  if (lines.length > outlined.length) out.push(`${DIM} ⋯ ${lines.length - outlined.length} more lines${lines.length > maxWhole ? " (outline)" : ""}${RESET}`);

  return out;
}

const tagOf = (f: AnalyzedFile): string => {
  if (f.repeats?.length) return ` (the same change in ${f.repeats.length} more file${f.repeats.length === 1 ? "" : "s"}, listed below)`;

  if (f.status === "modified") return "";

  return f.status === "renamed" ? ` (renamed from ${f.oldPath}${f.similarity !== undefined ? `, ${f.similarity}%` : ""})` : ` (${f.status})`;
};

function renderFile(f: AnalyzedFile, options: FocusOptions, r: Rendered) {
  const cs = changes(f);

  if (f.noise) {
    bump(r.hidden, f.noise);
    const { added, removed } = countChangedLines(cs);
    r.collapsed.push(`  ${fileName(f)}  ${f.noise}${f.sameAs ? ` of ${f.sameAs}` : ""}${added + removed ? ` +${added} −${removed}` : ""}`);

    return;
  }

  for (const c of cs) if (c.noise && !c.silent) bump(r.hidden, c.noise);

  if (!showsFile(f)) {
    // nothing but silent blocks: not even a collapsed line; else nothing here but noise blocks, reported as one collapsed line
    if (!cs.every((c) => c.silent)) r.collapsed.push(`  ${fileName(f)}  ${tally(countKinds(cs))}`);

    return;
  }

  r.shownFiles++;
  r.shownChanges += cs.filter(isSignal).length;

  const shown = countChangedLines(cs.filter(isSignal));

  r.body.push(`${BOLD}── ${f.path}${RESET}${DIM}${tagOf(f)} ${RESET}${GREEN}+${shown.added}${RESET} ${RED}−${shown.removed}${RESET}`);

  if (f.binary) r.body.push(`${DIM} binary file differs${RESET}`);

  const whole = f.status === "added" || f.status === "deleted";

  r.body.push(...(whole ? wholeFileLines(f, cs, options.maxWholeFileLines ?? MAX_WHOLE_FILE_LINES) : hunkLines(f, options.context)), "");
}

/** The mini diff: files with real changes first, then one line per file that was all noise. */
function renderFocused(files: AnalyzedFile[], options: FocusOptions = {}): string {
  if (!files.length) return "";

  const r: Rendered = { hidden: new Map(), body: [], collapsed: [], shownFiles: 0, shownChanges: 0 };

  for (const f of files) renderFile(f, options, r);

  const summary = `${BOLD}focused diff${RESET} ${CYAN}${r.shownFiles} of ${files.length} file${files.length === 1 ? "" : "s"}, ${r.shownChanges} change${r.shownChanges === 1 ? "" : "s"}${RESET}${r.hidden.size ? `${DIM} · hidden: ${tally(r.hidden)}${RESET}` : ""}`;
  const tail = r.collapsed.length ? [`${DIM}collapsed${RESET}`, ...r.collapsed.map((l) => `${DIM}${l}${RESET}`), ""] : [];

  return [summary, "", ...r.body, ...tail].join("\n");
}

/** One row of a side-by-side view: a full-width note, or the old line on the left and the new one on the right. */
export type SideRow = { note: string } | { left?: { text: string; removed: boolean }; right?: { text: string; added: boolean } };

/**
 * One file as side-by-side rows with the same cuts as `renderFocused`: noise blocks become one-line notes, context is
 * trimmed to `CONTEXT_LINES` beside a change, a removed run sits beside the added run that replaced it, and a new or
 * deleted file is outlined down one side. A file with nothing worth reading is a single note.
 */
export function sideRows(f: AnalyzedFile, maxWhole = MAX_WHOLE_FILE_LINES, context = CONTEXT_LINES): SideRow[] {
  const cs = changes(f);

  if (f.noise) return [{ note: `${f.noise}${f.sameAs ? ` of ${f.sameAs}` : ""} (hidden)` }];

  if (!showsFile(f)) return cs.every((c) => c.silent) ? [] : [{ note: `${tally(countKinds(cs))} (hidden)` }];

  if (f.binary) return [{ note: "binary file differs" }];

  if (f.status === "added" || f.status === "deleted") return wholeFileRows(f, cs, maxWhole);

  const rows: SideRow[] = [];
  const quiet = new Map<Noise, number>();

  for (const h of f.hunks) {
    if (hasSignal(h)) rows.push({ note: h.header }, ...hunkRows(h, context));
    else countQuiet(h, quiet);
  }

  if (quiet.size) rows.push({ note: `\u22ef also hidden: ${tally(quiet)}` });

  return rows;
}

/** An added or deleted file, outlined down one side. */
function wholeFileRows(f: AnalyzedFile, cs: readonly Change[], maxWhole: number): SideRow[] {
  const added = f.status === "added";
  const lines = cs.flatMap((c) => (added ? c.added : c.removed));
  const shown = outline(lines, langOf(f.path), maxWhole).map(noCr);
  const rows: SideRow[] = shown.map((text) => (added ? { right: { text, added: true } } : { left: { text, removed: true } }));

  if (lines.length > shown.length) rows.push({ note: `\u22ef ${lines.length - shown.length} more lines` });

  return rows;
}

/** The rows of one hunk with a signal block: context beside the changes, a removed run beside the added run that replaced it. */
function hunkRows(h: AnalyzedHunk, context: number): SideRow[] {
  const rows: SideRow[] = [];

  h.parts.forEach((p, i) => {
    if (p.context) {
      for (const l of keptContext(h.parts, i, context)) rows.push({ left: { text: noCr(l), removed: false }, right: { text: noCr(l), added: false } });
    } else if (p.silent) {
      return;
    } else if (p.noise) {
      rows.push({ note: marker(p, p.noise) });
    } else {
      for (let k = 0; k < Math.max(p.removed.length, p.added.length); k++) {
        const old = p.removed[k];
        const now = p.added[k];
        rows.push({ left: old === undefined ? undefined : { text: noCr(old), removed: true }, right: now === undefined ? undefined : { text: noCr(now), added: true } });
      }

      if (p.layout) rows.push({ note: `\u22ef ${Noise.Format} ${p.layout} more line${p.layout === 1 ? "" : "s"} re-indented or reflowed` });
    }
  });

  return rows;
}

/** Unified diff text in, mini diff out. */
export const focusedDiff = (diffText: string, options: FocusOptions = {}): string => renderFocused(analyze(parseDiff(diffText), options), options);

interface HiddenStats {
  /** Files hidden whole (generated, new tests, renames, mode changes). */
  files: number;
  blocks: number;
  lines: number;
}

export interface Stats {
  files: number;
  /** Files with something left to read. */
  review: number;
  lines: number;
  /** Changed lines in the files with something left to read, less the noise blocks inside them. */
  reviewLines: number;
  hidden: Map<Noise, HiddenStats>;
}

const lineCount = (cs: readonly Change[]) => cs.reduce((n, c) => n + c.added.length + c.removed.length, 0);

const layoutCount = (cs: readonly Change[]) => cs.reduce((n, c) => n + (c.layout ?? 0), 0);

/** How much of the diff is left to read: files and changed lines before and after, and what hid the rest. */
export function statsOf(files: AnalyzedFile[]): Stats {
  const hidden = new Map<Noise, HiddenStats>();

  const slot = (k: Noise) => {
    const have = hidden.get(k) ?? { files: 0, blocks: 0, lines: 0 };

    hidden.set(k, have);

    return have;
  };

  let review = 0;
  let lines = 0;
  let reviewLines = 0;

  for (const f of files) {
    const cs = changes(f);
    lines += lineCount(cs) + layoutCount(cs);

    if (f.noise) {
      const h = slot(f.noise);
      h.files++;
      h.lines += lineCount(cs);
      continue;
    }

    if (layoutCount(cs)) slot(Noise.Format).lines += layoutCount(cs);

    for (const c of cs) {
      if (!c.noise) continue;

      const h = slot(c.noise);
      h.blocks++;
      h.lines += lineCount([c]);
    }

    if (showsFile(f)) {
      review++;
      reviewLines += lineCount(cs.filter(isSignal));
    }
  }

  return { files: files.length, review, lines, reviewLines, hidden };
}

const pct = (before: number, after: number) => (before ? `${Math.round((100 * (after - before)) / before)}%` : "-");

/** `overbridge diff --focused --stats`: the numbers behind the mini diff. */
export function renderStats(s: Stats): string {
  const rows = [`files  ${s.files} \u2192 ${s.review}  (${pct(s.files, s.review)})`, `lines  ${s.lines} \u2192 ${s.reviewLines}  (${pct(s.lines, s.reviewLines)})`];

  for (const [kind, h] of s.hidden) rows.push(`  ${kind.padEnd(10)} ${h.files ? `${h.files} file${h.files === 1 ? "" : "s"}, ` : ""}${h.blocks ? `${h.blocks} block${h.blocks === 1 ? "" : "s"}, ` : ""}${h.lines} lines`);

  return rows.join("\n");
}

/** The stats of a unified diff. */
export const focusedStats = (diffText: string, options: FocusOptions = {}): string => renderStats(statsOf(analyze(parseDiff(diffText), options)));
