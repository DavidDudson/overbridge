import type { FileDiff } from "./focused-diff";

/**
 * The assertion-density gate: reads a branch's diff (and the new text of its test files) and finds tests that cannot fail,
 * coverage thresholds that went down and assertions that got weaker. Pure: no I/O, no imports beyond the diff types.
 */

export const AssertionRule = {
  NoAssertions: "no-assertions",
  ThresholdLowered: "threshold-lowered",
  Weakened: "weakened",
  Snapshot: "snapshot",
  TestHeavy: "test-heavy",
  MockHeavy: "mock-heavy",
} as const;

export type AssertionRule = (typeof AssertionRule)[keyof typeof AssertionRule];

export const Severity = { Fail: "fail", Warn: "warn" } as const;

export type Severity = (typeof Severity)[keyof typeof Severity];

export interface Finding {
  rule: AssertionRule;
  severity: Severity;
  file: string;
  /** 1-based line in the new file, when the finding has one. */
  line?: number;
  message: string;
}

export interface GateOptions {
  /** Extra function names that count as an assertion (project helpers such as `expectOk`). */
  helpers?: readonly string[];
  /** New text of a file by path (only test files are read). */
  read: (path: string) => string | undefined;
}

const TEST_FILE = /(^|\/)(tests?|__tests__)\/|\.(test|spec)\.[cm]?[jt]sx?$/;
const COVERAGE_FILE = /(^|\/)(vitest|vite|jest)\.(config|workspace)\.[^/]*$|(^|\/)(bunfig\.toml|package\.json|\.nycrc[^/]*|\.c8rc[^/]*)$/;

export const isTestFile = (path: string) => TEST_FILE.test(path);

const CODE_FILE = /\.(?:[cm]?[jt]sx?|rs|kt|java|py|go|vue|svelte)$/;
const RUST_TEST = /(^|\/)tests?\.rs$|_tests?\.rs$|(^|\/)tests\/.*\.rs$/;

/** A source or test code file: what the test-to-source ratio counts (fixtures, docs and configs are neither). */
export const isCodeFile = (path: string) => CODE_FILE.test(path);

const isTestCode = (path: string) => isCodeFile(path) && (TEST_FILE.test(path) || RUST_TEST.test(path));

const isCoverageFile = (path: string) => COVERAGE_FILE.test(path);

/** A `/` starts a regex literal, not a division, after an operator or an opening bracket. */
function regexAllowed(src: string, at: number): boolean {
  let j = at - 1;

  while (j >= 0 && (src[j] === " " || src[j] === "\t")) j--;

  return j < 0 || "(,=:[!&|?{};".includes(src[j]!) || src[j] === "\n";
}

/** The offset where the line comment starting at `at` ends. */
function lineCommentEnd(src: string, at: number): number {
  let j = at;

  while (j < src.length && src[j] !== "\n") j++;

  return j;
}

/** The offset just past the block comment starting at `at`. */
function blockCommentEnd(src: string, at: number): number {
  const end = src.indexOf("*/", at + 2);

  return end < 0 ? src.length : end + 2;
}

/** The offset of the `/` that closes the regex literal opened at `at` (or where the scan stopped). */
function regexEnd(src: string, at: number): number {
  let j = at + 1;
  let cls = false;

  while (j < src.length && src[j] !== "\n" && (cls || src[j] !== "/")) {
    if (src[j] === "\\") j++;
    else if (src[j] === "[") cls = true;
    else if (src[j] === "]") cls = false;

    j++;
  }

  return j;
}

/** The offset of the quote `c` that closes the string opened at `at` (or where the scan stopped). */
function stringEnd(src: string, at: number, c: string): number {
  let j = at + 1;

  while (j < src.length && src[j] !== c) {
    if (src[j] === "\\") j++;
    else if (c !== "`" && src[j] === "\n") break;

    j++;
  }

  return j;
}

/** Source with string, template and comment contents blanked (length and newlines kept), so scans see code only. */
export function mask(src: string): string {
  const out = src.split("");

  const blank = (from: number, to: number) => {
    for (let i = from; i < to; i++) if (out[i] !== "\n") out[i] = " ";
  };

  let i = 0;

  while (i < src.length) {
    const c = src[i]!;
    const n = src[i + 1];

    if (c === "/" && n === "/") {
      const j = lineCommentEnd(src, i);
      blank(i, j);
      i = j;
    } else if (c === "/" && n === "*") {
      const j = blockCommentEnd(src, i);
      blank(i, j);
      i = j;
    } else if (c === "/" && regexAllowed(src, i)) {
      const j = regexEnd(src, i);
      blank(i + 1, Math.min(j, src.length));
      i = j + 1;
    } else if (c === '"' || c === "'" || c === "`") {
      const j = stringEnd(src, i, c);
      blank(i + 1, Math.min(j, src.length));
      i = j + 1;
    } else {
      i++;
    }
  }

  return out.join("");
}

const lineAt = (text: string, offset: number) => {
  let n = 1;

  for (let i = 0; i < offset; i++) if (text[i] === "\n") n++;

  return n;
};

/** The offset just past the bracket that closes the one at `open`, or -1. */
function closeOf(masked: string, open: number): number {
  let depth = 0;

  for (let i = open; i < masked.length; i++) {
    const c = masked[i]!;

    if (c === "(" || c === "{" || c === "[") depth++;
    else if (c === ")" || c === "}" || c === "]") {
      depth--;

      if (depth === 0) return i + 1;
    }
  }

  return -1;
}

export interface TestBlock {
  name: string;
  startLine: number;
  endLine: number;
  /** The masked text of the whole call. */
  body: string;
}

/** How far past the opening parenthesis a test's quoted name is looked for. */
const NAME_LOOKAHEAD = 40;

const TEST_CALL = /(?<![\w.$])(?:test|it)(?:\.(?:only|concurrent|sequential|failing|each))*\s*(?=\()/g;

/** The `test(...)` / `it(...)` calls of a file, with `.each(table)(name, fn)` read as one call. */
export function testBlocks(src: string): TestBlock[] {
  const masked = mask(src);
  const blocks: TestBlock[] = [];

  for (const m of masked.matchAll(TEST_CALL)) {
    const open = m.index + m[0].length;
    let end = closeOf(masked, open);

    if (end < 0) continue;

    if (m[0].includes(".each")) {
      const next = /^\s*\(/.exec(masked.slice(end));

      if (next) end = closeOf(masked, end + next[0].length - 1);

      if (end < 0) continue;
    }

    const quoted = /^\(\s*(["'`])/.exec(src.slice(open, open + NAME_LOOKAHEAD));
    const nameEnd = quoted ? src.indexOf(quoted[1]!, open + quoted[0].length) : -1;
    const name = quoted && nameEnd > 0 ? src.slice(open + quoted[0].length, nameEnd) : "(unnamed)";

    blocks.push({ name, startLine: lineAt(masked, m.index), endLine: lineAt(masked, end), body: masked.slice(m.index, end) });
  }

  return blocks;
}

const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

const assertionRe = (helpers: readonly string[]) =>
  new RegExp(
    [
      "\\bexpect(?:TypeOf)?\\s*[.(]",
      "\\bassert(?:[A-Z]\\w*)?\\s*[.(]",
      "\\bt\\.(?:is|not|true|false|truthy|falsy|deepEqual|notDeepEqual|throws|throwsAsync|notThrows|regex|snapshot|pass|fail)\\w*\\(",
      "\\.should\\b",
      "\\bfail\\s*\\(",
      ...helpers.map((h) => `\\b${escapeRe(h)}\\s*\\(`),
    ].join("|"),
    "g",
  );

/** Assertions in a test body: `expect.assertions(0)` and `expect.hasAssertions` set up a check but are not one. */
export function countAssertions(body: string, helpers: readonly string[] = []): number {
  const stripped = body.replace(/\bexpect\.(?:assertions|hasAssertions)\s*\(\s*\d*\s*\)/g, "");

  return [...stripped.matchAll(assertionRe(helpers))].length;
}

const addedLines = (f: FileDiff) => f.hunks.flatMap((h) => h.lines.filter((l) => l.kind === "+"));
const removedLines = (f: FileDiff) => f.hunks.flatMap((h) => h.lines.filter((l) => l.kind === "-"));

function noAssertions(file: FileDiff, opts: GateOptions): Finding[] {
  const src = opts.read(file.path);

  if (src === undefined) return [{ rule: AssertionRule.NoAssertions, severity: Severity.Warn, file: file.path, message: "could not read this changed test file, so it was not checked" }];

  const added = new Set(addedLines(file).map((l) => l.no));

  if (!added.size) return [];

  const out: Finding[] = [];

  for (const b of testBlocks(src)) {
    let touched = false;

    for (let n = b.startLine; n <= b.endLine && !touched; n++) touched = added.has(n);

    if (touched && countAssertions(b.body, opts.helpers) === 0) {
      out.push({ rule: AssertionRule.NoAssertions, severity: Severity.Fail, file: file.path, line: b.startLine, message: `test "${b.name}" has no assertion, so it cannot fail` });
    }
  }

  return out;
}

const THRESHOLD = /\b(coverageThreshold|lines?|branch(?:es)?|functions?|statements?)["']?\s*[:=]\s*(\d+(?:\.\d+)?)/g;

const thresholdsOf = (lines: readonly { text: string }[]) => {
  const by = new Map<string, number[]>();

  for (const l of lines) {
    for (const m of l.text.matchAll(THRESHOLD)) {
      const key = m[1]!.replace(/(?:es|s)$/, "");
      by.set(key, [...(by.get(key) ?? []), Number(m[2])]);
    }
  }

  for (const v of by.values()) v.sort((a, b) => a - b);

  return by;
};

/** Whether some old value has no new value at least as high to stand for it (a value that moved within the file still counts as kept). */
function unmatched(was: readonly number[], now: readonly number[]): boolean {
  const free = [...now];

  for (const v of [...was].sort((a, b) => b - a)) {
    const at = free.findIndex((n) => n >= v);

    if (at < 0) return true;

    free.splice(at, 1);
  }

  return false;
}

function thresholdsLowered(file: FileDiff): Finding[] {
  const before = thresholdsOf(removedLines(file));
  const after = thresholdsOf(addedLines(file));
  const out: Finding[] = [];

  for (const [key, was] of before) {
    const now = after.get(key) ?? [];
    const lowered = unmatched(was, now);

    if (lowered) {
      const line = addedLines(file)[0]?.no;
      const finding: Finding = { rule: AssertionRule.ThresholdLowered, severity: Severity.Fail, file: file.path, message: `coverage threshold "${key}" lowered or removed (was ${was.join(", ")}, now ${now.length ? now.join(", ") : "none"})` };

      if (line !== undefined) finding.line = line;

      out.push(finding);
    }
  }

  return out;
}

const STRONG = /\.(?:toBe|toEqual|toStrictEqual|toMatchObject|toHaveLength|toThrow\w*|toHaveBeenCalledWith|toMatchSnapshot|toMatchInlineSnapshot)\(/g;
const WEAK = /\.(?:toBeTruthy|toBeFalsy|toBeDefined|toBeUndefined|toBeNull|toBeInstanceOf|toBeGreaterThan(?:OrEqual)?|toBeLessThan(?:OrEqual)?)\(/g;
const SKIP_MARK = /\b(?:it|test|describe)\.(?:skip|todo)\b|\bx(?:it|describe|test)\b/;
const ANY_ASSERT = /\bexpect(?:TypeOf)?\s*[.(]|\bassert(?:[A-Z]\w*)?\s*[.(]/g;

const count = (lines: readonly { text: string }[], re: RegExp) => lines.reduce((n, l) => n + [...l.text.matchAll(re)].length, 0);

function weakened(file: FileDiff): Finding[] {
  const added = addedLines(file);
  const removed = removedLines(file);
  const line = added[0]?.no;
  const at = line === undefined ? {} : { line };
  const out: Finding[] = [];
  const skips = added.filter((l) => SKIP_MARK.test(l.text));
  const skipsBefore = removed.filter((l) => SKIP_MARK.test(l.text)).length;

  if (skips.length > skipsBefore) out.push({ rule: AssertionRule.Weakened, severity: Severity.Warn, file: file.path, line: skips[0]!.no, message: "a test was skipped or turned into a todo" });

  if (count(added, WEAK) > count(removed, WEAK) && count(removed, STRONG) > count(added, STRONG)) {
    out.push({ rule: AssertionRule.Weakened, severity: Severity.Warn, file: file.path, ...at, message: "a strong matcher (toBe, toEqual, ...) was swapped for a weak one (toBeTruthy, toBeDefined, ...)" });
  }

  const lost = count(removed, ANY_ASSERT) - count(added, ANY_ASSERT);

  if (lost > 0) out.push({ rule: AssertionRule.Weakened, severity: Severity.Warn, file: file.path, ...at, message: `net ${lost} fewer assertion${lost === 1 ? "" : "s"} in this file` });

  return out;
}

const SNAPSHOT = /\.(?:toMatchSnapshot|toThrowErrorMatchingSnapshot)\(|\binsta::|\bassert_(?:\w+_)?snapshot!/;
const INLINE_SNAPSHOT = /\.toMatchInlineSnapshot\(|\bassert_(?:\w+_)?inline_snapshot!/;
const MOCK = /\b(?:vi|jest)\.(?:mock|doMock|fn|spyOn)\b|\.mock(?:Implementation|ReturnValue|ResolvedValue|RejectedValue)(?:Once)?\(|#\[automock\]|\bmock!\s*\{/;

const addedCount = (f: FileDiff) => addedLines(f).length;

/** Added lines with strings and comments blanked, so a snapshot or mock named in a comment or a string is not counted. */
function codeAdded(f: FileDiff): { no: number; text: string }[] {
  const added = addedLines(f);
  const masked = mask(added.map((l) => l.text).join("\n")).split("\n");

  return added.map((l, i) => ({ no: l.no, text: masked[i] ?? "" }));
}

const ASSERT_RUST = /\b(?:debug_)?assert(?:_\w+)?!|\bmatches!/g;

const assertCount = (lines: readonly { text: string }[], helpers: readonly string[]) => lines.reduce((n, l) => n + countAssertions(l.text, helpers) + [...l.text.matchAll(ASSERT_RUST)].length, 0);

/** Tests that compare against a stored blob: they pass by construction and break on any change, so they pin the implementation. */
function snapshots(file: FileDiff): Finding[] {
  const added = codeAdded(file);
  const stored = added.find((l) => SNAPSHOT.test(l.text));
  const inline = added.find((l) => INLINE_SNAPSHOT.test(l.text));
  const out: Finding[] = [];

  if (file.status === "added" && file.path.endsWith(".snap")) out.push({ rule: AssertionRule.Snapshot, severity: Severity.Fail, file: file.path, message: "new snapshot file: assert the observable values with literals instead" });

  if (stored) out.push({ rule: AssertionRule.Snapshot, severity: Severity.Fail, file: file.path, line: stored.no, message: "a snapshot assertion was added: assert the observable values with literals instead" });

  if (inline) out.push({ rule: AssertionRule.Snapshot, severity: Severity.Warn, file: file.path, line: inline.no, message: "an inline snapshot was added: keep it small (under 10 lines) or assert literals" });

  return out;
}

/** A file that adds this many mock lines or more, and more mocks than assertions, checks the mocks, not the code. */
const MOCK_FLOOR = 8;

function mockHeavy(file: FileDiff, helpers: readonly string[]): Finding[] {
  const added = codeAdded(file);
  const mocks = added.filter((l) => MOCK.test(l.text));
  const asserts = assertCount(added, helpers);

  if (mocks.length < MOCK_FLOOR || mocks.length <= asserts) return [];

  return [{ rule: AssertionRule.MockHeavy, severity: Severity.Warn, file: file.path, line: mocks[0]!.no, message: `${mocks.length} mock lines against ${asserts} assertions added: inject a fake, or test one layer up` }];
}

/** A branch's added test lines above this, and above twice its added source lines, is a test-heavy diff. */
const TEST_LINE_FLOOR = 60;
const TEST_TO_SOURCE = 2;

function testHeavy(files: readonly FileDiff[]): Finding[] {
  const live = files.filter((f) => !f.binary && f.status !== "deleted" && isCodeFile(f.path));
  const tests = live.filter((f) => isTestCode(f.path)).reduce((n, f) => n + addedCount(f), 0);
  const source = live.filter((f) => !isTestCode(f.path)).reduce((n, f) => n + addedCount(f), 0);

  if (tests <= TEST_LINE_FLOOR || tests <= TEST_TO_SOURCE * source) return [];

  return [{ rule: AssertionRule.TestHeavy, severity: Severity.Warn, file: "(diff)", message: `${tests} test lines added against ${source} source lines (over ${TEST_TO_SOURCE}x): drop tests that restate the code, or fold them into a table` }];
}

/** A new file git does not track yet, as a diff that adds every line. */
export function addedFile(path: string, text: string): FileDiff {
  const lines = text.split("\n");

  if (lines.at(-1) === "") lines.pop();

  return { path, oldPath: path, status: "added", modeChange: false, binary: false, hunks: [{ header: "", lines: lines.map((l, i) => ({ kind: "+" as const, text: l, no: i + 1 })) }] };
}

/** Every finding for a branch's diff. Deleted files are not read. */
export function findAssertionProblems(files: readonly FileDiff[], opts: GateOptions): Finding[] {
  const out: Finding[] = [];

  for (const f of files) {
    if (f.binary) continue;

    // a deleted coverage config drops its thresholds; a deleted test has nothing to judge
    if (isCoverageFile(f.path)) out.push(...thresholdsLowered(f));

    if (f.status !== "deleted" && isTestFile(f.path)) out.push(...noAssertions(f, opts), ...weakened(f));

    if (f.status !== "deleted" && (isTestFile(f.path) || isTestCode(f.path) || f.path.endsWith(".snap"))) out.push(...snapshots(f), ...mockHeavy(f, opts.helpers ?? []));
  }

  out.push(...testHeavy(files));

  return out;
}

export const GateMode = { Fail: "fail", Warn: "warn", Off: "off" } as const;

export type GateMode = (typeof GateMode)[keyof typeof GateMode];

/** The exit code: only a `fail` finding under mode `fail` fails the run. */
export const exitCodeFor = (findings: readonly Finding[], mode: GateMode): number => (mode === GateMode.Fail && findings.some((f) => f.severity === Severity.Fail) ? 1 : 0);

export function renderFindings(findings: readonly Finding[], mode: GateMode): string {
  if (!findings.length) return "overbridge check --assertions: no assertion problems in the diff";

  const rows = findings.map((f) => `  ${f.severity === Severity.Fail ? "FAIL" : "warn"}  ${f.file}${f.line === undefined ? "" : `:${f.line}`}  ${f.message}`);
  const note = mode === GateMode.Warn ? " (check-assertions.mode: warn, not failing)" : "";

  return `overbridge check --assertions: ${findings.length} finding${findings.length === 1 ? "" : "s"}${note}\n${rows.join("\n")}`;
}
