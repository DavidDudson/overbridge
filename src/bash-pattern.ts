/**
 * What a Bash call is, for history, without its text: a normalised pattern, a profile of an interpreter script, the size of
 * what a tool returned and a class for why one failed. Pure; the hook calls `enrichCall` on each record it writes, and
 * `call-stats.ts` reads the fields back. A secret cannot reach history through any of it: words collapse to placeholders,
 * a script is reduced to counts and module names, a failure to one of a fixed set of classes.
 */
import { type ClaudeRecord, type HookPayload, runningSegment, type ScriptProfile } from "./history";
import { isJsonObject, isJsonString, type JsonValue, stringField } from "./json";
import { isNotFoundError, missingRead, type PathScope } from "./missing-path";
import { shellView } from "./shell-view";

/** The longest pattern kept. */
const MAX_PATTERN = 200;

/** Programs whose next word is a subcommand or task, kept in the pattern: `git status`, `nx run`, `bun test`. */
const SUBCOMMANDS = new Set(["git", "gh", "cargo", "nix", "docker", "kubectl", "systemctl", "go", "brew", "terraform", "helm", "overbridge", "tmux", "just", "make", "nx", "bun", "bunx", "npm", "pnpm", "yarn", "turbo", "mise"]);

/** Programs whose second subcommand word is a verb worth keeping: `gh pr view`, `overbridge review plan`. */
const SECOND_LEVEL = new Map<string, ReadonlySet<string>>([
  ["gh", new Set(["pr", "issue", "run", "repo", "release", "workflow", "stack", "project", "label", "auth", "cache"])],
  ["docker", new Set(["compose", "container", "image", "volume", "network"])],
  ["kubectl", new Set(["config", "rollout"])],
  ["overbridge", new Set(["review", "ci", "ship", "config", "repo", "server", "stats", "watch", "silence", "mods", "prs"])],
]);

/** Programs that run the command after them. */
const RUNNERS = new Set(["bunx", "npx", "pnpx", "xargs", "timeout", "env", "time", "nice", "sudo"]);

/** Words that open a clause of a compound command; the command after them is the one that runs. */
const LEAD = new Set(["do", "then", "else", "elif", "if", "while", "until", "!", "{"]);

/** Shell keywords: kept as they are, since they say what the command is (a loop, a condition). */
const KEYWORDS = new Set(["for", "while", "until", "do", "done", "if", "then", "else", "elif", "fi", "in", "case", "esac", "!", "{", "}"]);

const SHELLS = /^(?:bash|sh|zsh|dash)$/;

interface Scan {
  out: string[];
  word: string;
  quote: string;
}

function flushWord(s: Scan): void {
  if (s.word !== "") s.out.push(s.word);
  s.word = "";
}

/** One character inside quotes; returns the index of the last character consumed. */
function scanQuoted(s: Scan, text: string, start: number): number {
  let i = start;
  const c = text[i]!;

  s.word += c;

  if (c === "\\" && s.quote === '"') s.word += text[++i] ?? "";
  else if (c === s.quote) s.quote = "";

  return i;
}

/** An `&` or `|` outside quotes (not a redirect); returns the index of the last character consumed. */
function scanOperator(s: Scan, text: string, start: number): number {
  const c = text[start]!;

  flushWord(s);

  if (text[start + 1] === c) {
    s.out.push(c + c);

    return start + 1;
  }

  s.out.push(c === "|" ? "|" : ";");

  return start;
}

/** One character outside quotes; returns the index of the last character consumed. */
function scanBare(s: Scan, text: string, start: number): number {
  let i = start;
  const c = text[i]!;

  if (c === "'" || c === '"') {
    s.quote = c;
    s.word += c;
  } else if (c === "\\") s.word += c + (text[++i] ?? "");
  else if (/\s/.test(c) && c !== "\n") flushWord(s);
  else if (c === "\n" || c === ";") {
    flushWord(s);
    s.out.push(";");
  } else if ((c === "&" || c === "|") && text[i - 1] !== ">" && text[i - 1] !== "<") i = scanOperator(s, text, i);
  else s.word += c;

  return i;
}

/** Split a command into words and operators (`&&`, `||`, `;`, `|`, newline), keeping quoted text inside its word. */
function tokenize(text: string): string[] {
  const s: Scan = { out: [], word: "", quote: "" };

  for (let i = 0; i < text.length; i++) i = s.quote ? scanQuoted(s, text, i) : scanBare(s, text, i);

  flushWord(s);

  return s.out;
}

const isOperator = (t: string) => t === "&&" || t === "||" || t === ";" || t === "|";

/** One word of a command as the pattern keeps it: a flag by name, a placeholder for anything that is data. */
/** The only words kept after a `program:` prefix (an Nx or just target); any other would carry a password or token. */
const TARGETS: ReadonlySet<string> = new Set(["build", "test", "lint", "typecheck", "serve", "e2e", "format", "dev", "start", "up", "down", "check"]);

/** Words that collapse by their shape alone, tried in order. */
const WORD_RULES: readonly (readonly [RegExp, (w: string) => string])[] = [
  [/^\d*(?:>>?|<<?|&>|>&)/, () => ">"],
  [/^--[A-Za-z][\w-]*(?:=.*)?$/, (w) => w.replace(/=.*$/, "")],
  // a short flag may carry its value glued on (`-pSECRET`): keep the flag letter or a short cluster, drop the rest
  [/^-[A-Za-z][\w-]*(?:=.*)?$/, (w) => (/^-[A-Za-z]{1,3}$/.test(w) ? w : w.slice(0, 2))],
  [/^\w+=/, () => "VAR="],
  [/^\$/, () => "$"],
  [/^["']/, () => "S"],
  [/^[a-z]+:\/\//i, () => "URL"],
  [/^-?\d+$/, () => "N"],
];

function collapseWord(w: string): string {
  for (const [re, collapse] of WORD_RULES) if (re.test(w)) return collapse(w);

  if (/^[0-9a-f]{7,64}$/i.test(w) && /\d/.test(w) && /[a-f]/i.test(w)) return "H";

  const target = /^[\w.@/-]+:([a-z][\w-]*)$/.exec(w);

  if (target) return TARGETS.has(target[1]!) ? `A:${target[1]}` : "A";

  // a jq filter or a dotfile has a leading dot and no folder
  if (/^\.[^/]*$/.test(w)) return "A";

  const ext = /\.(\w{1,6})$/.exec(w);

  if (w.includes("/") || ext) return `P${ext ? `.${ext[1]}` : ""}`;

  return "A";
}

/** Collapse runs of the same placeholder: `P P P` is `P+`. */
function squeeze(words: readonly string[]): string[] {
  const out: string[] = [];
  let count = 0;

  for (const w of words) {
    if (/^(?:P(?:\.\w+)?|A|N|S|H|URL|\$)$/.test(w) && out.at(-1)?.replace(/\+$/, "") === w) {
      if (count++ === 0) out[out.length - 1] += "+";
    } else {
      out.push(w);
      count = 0;
    }
  }

  return out;
}

interface PatternResult {
  pattern: string;
  segs: number;
  pipes: number;
}

const SUBCOMMAND_WORD = /^[a-z][a-z0-9:_-]*$/;

/** `bash -c '<body>'` or a runner (`timeout 5 cmd`): the pattern of what runs inside, or undefined when the program wraps nothing. */
function wrappedPattern(program: string, rest: readonly string[], depth: number): string | undefined {
  if (depth >= 2) return undefined;

  if (SHELLS.test(program)) {
    const c = rest.findIndex((w) => /^-\w*c$/.test(w));
    const body = c >= 0 ? rest[c + 1] : undefined;

    if (body !== undefined && /^(["']).*\1$/s.test(body)) return `${program} -c [${patternOf(body.slice(1, -1), depth + 1).pattern}]`;
  }

  if (RUNNERS.has(program)) {
    const at = rest.findIndex((w) => !w.startsWith("-") && !/^\d+[smhd]?$/.test(w));

    if (at >= 0) return `${[program, ...squeeze(rest.slice(0, at).map(collapseWord))].join(" ")} ${segmentPattern(rest.slice(at), depth + 1)}`;
  }

  return undefined;
}

/** The program and the subcommand words that follow it; removes them from `rest`. */
function subcommandWords(program: string, rest: string[]): string[] {
  const out = [program];
  const sub = rest[0];

  if (!SUBCOMMANDS.has(program) || sub === undefined || !SUBCOMMAND_WORD.test(sub)) return out;

  out.push(sub);
  rest.shift();

  if (SECOND_LEVEL.get(program)?.has(sub) && rest[0] !== undefined && SUBCOMMAND_WORD.test(rest[0])) out.push(rest.shift()!);

  return out;
}

function programPattern(program: string, rest: string[], depth: number): string {
  const wrapped = wrappedPattern(program, rest, depth);

  if (wrapped !== undefined) return wrapped;

  const sub = rest[0];
  const out = subcommandWords(program, rest);
  const dash = program === "overbridge" && (sub === "check" || sub === "shell") ? rest.indexOf("--") : -1;

  if (dash >= 0 && depth < 2) {
    const head = squeeze(rest.slice(0, dash).map(collapseWord));

    return [...out, ...head, "--", segmentPattern(rest.slice(dash + 1), depth + 1)].join(" ");
  }

  return squeeze([...out, ...rest.map(collapseWord)]).join(" ");
}

const isAssignment = (w: string) => /^\w+=/.test(w);

/** The pattern of one simple command's words. `overbridge check|shell <repo> -- cmd` carries the pattern of `cmd`. */
function segmentPattern(words: readonly string[], depth: number): string {
  const list = words.filter((w) => !isAssignment(w) || words.every(isAssignment));
  const lead: string[] = [];

  while (list.length > 1 && LEAD.has(list[0]!)) lead.push(list.shift()!);

  if (lead.length) return [...lead, segmentPattern(list, depth)].join(" ");

  const first = list[0] ?? "";

  if (KEYWORDS.has(first)) return squeeze(list.map((w, i) => (i === 0 || KEYWORDS.has(w) ? w : collapseWord(w)))).join(" ");

  const program = first.replace(/^["']|["']$/g, "").split("/").pop() ?? "";

  if (!/^[\w.+-]+$/.test(program)) return squeeze(list.map(collapseWord)).join(" ");

  return programPattern(program, list.slice(1), depth);
}

function patternOf(text: string, depth: number): PatternResult {
  const parts: string[] = [];
  let segment: string[] = [];
  let segs = 0;
  let pipes = 0;

  const close = () => {
    if (segment.length) {
      parts.push(segmentPattern(segment, depth));

      if (!KEYWORDS.has(segment[0]!)) segs++;
    }

    segment = [];
  };

  for (const t of tokenize(shellView(text))) {
    if (isOperator(t)) {
      close();

      // a blank line or a leading operator joins nothing
      if (parts.length === 0 || isOperator(parts.at(-1)!)) continue;

      parts.push(t);

      if (t === "|") pipes++;
    } else segment.push(t);
  }

  close();

  while (parts.length && isOperator(parts.at(-1)!)) parts.pop();

  const pattern = parts.join(" ");

  return { pattern: pattern.length > MAX_PATTERN ? `${pattern.slice(0, MAX_PATTERN - 1)}…` : pattern, segs, pipes };
}

/** The normalised pattern of a Bash command, and how many commands it chains and pipes. Empty pattern when nothing readable. */
export function bashPattern(command: string): PatternResult {
  return patternOf(command, 0);
}

export const INTERPRETERS = /^(?:python[\d.]*|node|bun|deno|ruby|perl)$/;

const MODULE_NAME = /^(?:@[\w.-]+\/)?[\w.-]+/;

/** Rough counts of what a script does with files, by pattern. Not a parser; it says "reads many files" or "rewrites them". */
const WRITES = /\.write(?:_text|_bytes|FileSync|File)?\(|open\([^)]*['"][wax]\+?b?['"]|json\.dump\(|Bun\.write\(|writeFileSync\(|fs\.(?:rename|copyFile)/g;
const READS = /open\(|\.read_text\(|\.read_bytes\(|json\.load\(|readFileSync\(|Bun\.file\(|readdirSync\(|\.glob\(|rglob\(|os\.walk\(|listdir\(/g;

function importsOf(body: string, interp: string): string[] {
  const names = new Set<string>();
  const py = interp.startsWith("python");
  const re = py ? /^\s*(?:import|from)\s+([A-Za-z_]\w*)/gm : /(?:require\(\s*|from\s+|import\s+)['"]([^'"]+)['"]/g;

  for (const m of body.matchAll(re)) {
    const raw = m[1]!;

    names.add(py || !raw.startsWith(".") ? (MODULE_NAME.exec(raw.replace(/^node:/, ""))?.[0] ?? raw) : "(local)");
  }

  return [...names].slice(0, 8);
}

/** The script text a command feeds an interpreter: a heredoc body or a `-c`/`-e` snippet. */
function scriptSource(command: string): string | undefined {
  const heredoc = /<<-?\s*['"]?(\w+)['"]?[^\n]*\n([\s\S]*?)\n\s*\1\b/.exec(command)?.[2];

  return heredoc ?? /\s-[ce]\s+(["'])([\s\S]*?)\1(?:\s|$)/.exec(command)?.[2];
}

/** The script a command feeds an interpreter (heredoc, `-c`/`-e` snippet) and what it does, or undefined when none runs. */
export function scriptProfile(command: string): ScriptProfile | undefined {
  const running = runningSegment(command);
  const interp = (running.split(/\s+/).find((w) => !/^\w+=/.test(w)) ?? "").split("/").pop() ?? "";

  if (!INTERPRETERS.test(interp)) return undefined;

  const body = scriptSource(command);

  if (body === undefined) return /\s-m\s/.test(running) || !/\.\w+(?:\s|$)/.test(running) ? undefined : { interp, bytes: 0, imports: [], reads: 0, writes: 0 };

  const writes = body.match(WRITES)?.length ?? 0;
  const reads = Math.max(0, (body.match(READS)?.length ?? 0) - writes);
  const imports = importsOf(body, interp);
  const profile: ScriptProfile = { interp, bytes: body.length, imports, reads, writes };

  if (imports.includes("json") || /json\.(?:load|dump)|JSON\.(?:parse|stringify)/.test(body)) profile.json = true;

  return profile;
}

/** What a tool returned, in characters: stdout (a Bash call's, else all the text the response holds), stderr, and the lines of stdout. */
export function outputSize(response: JsonValue | undefined): { out: number; err: number; lines: number } | undefined {
  if (response === undefined || response === null) return undefined;

  const lines = (s: string) => (s === "" ? 0 : s.split("\n").length - (s.endsWith("\n") ? 1 : 0));

  if (isJsonString(response)) return { out: response.length, err: 0, lines: lines(response) };

  if (!isJsonObject(response)) return undefined;

  const stdout = stringField(response, "stdout");
  const stderr = stringField(response, "stderr");

  if (stdout !== undefined || stderr !== undefined) return { out: stdout?.length ?? 0, err: stderr?.length ?? 0, lines: lines(stdout ?? "") };

  let total = 0;
  let nl = 0;

  const walk = (v: JsonValue, depth: number): void => {
    if (isJsonString(v)) {
      total += v.length;
      nl += lines(v);
    } else if (depth < 3 && Array.isArray(v)) for (const x of v) walk(x, depth + 1);
    else if (depth < 3 && isJsonObject(v)) for (const [k, x] of Object.entries(v)) if (k !== "type" && x !== undefined) walk(x, depth + 1);
  };

  walk(response, 0);

  return { out: total, err: 0, lines: nl };
}

const FAIL_CLASSES: readonly [RegExp, string][] = [
  [/overbridge guard|PreToolUse.*hook|permission denied for|was blocked|not allowed/i, "refused"],
  [/command not found/i, "command not found"],
  [/no such file or directory|ENOENT/i, "no such file"],
  [/permission denied|EACCES/i, "permission denied"],
  [/syntax error|unexpected token|unterminated/i, "shell syntax"],
  [/unknown option|unrecognized (?:option|argument)|invalid option|unknown flag|unexpected argument/i, "bad flag"],
  [/timed out|timeout|exit code 124/i, "timeout"],
  [/exit code 137|killed|out of memory/i, "killed"],
  [/already exists/i, "already exists"],
  [/merge conflict|conflict/i, "conflict"],
  [/rate limit|api rate|HTTP 429|HTTP 403/i, "rate limit"],
  [/ECONNREFUSED|could not resolve|connection (?:refused|reset)|network is unreachable/i, "network"],
  [/not found|does not exist|unknown command|no such/i, "not found"],
  [/usage:/i, "usage"],
];

/** Why a tool call failed, as a fixed class and its exit code: `exit 1: not found`. Never any of the message. */
export function failureClass(error: string, interrupted = false): string {
  if (interrupted) return "interrupted";

  const code = /Exit code (\d+)/i.exec(error)?.[1];
  // a failed `overbridge check` ends with `overbridge check failed [<kind>]` (kind: test, lint, typecheck, build, queue, timeout, killed, other; ` unchanged` after it for a replay), so it is not "other"
  const check = /overbridge check failed \[([a-z ]+)\]/.exec(error)?.[1];
  const cls = check === undefined ? (FAIL_CLASSES.find(([re]) => re.test(error))?.[1] ?? "other") : `check ${check}`;

  return `${code === undefined ? "error" : `exit ${code}`}: ${cls}`;
}

/** The pattern, segment and pipe counts and script profile of a Bash call's start. */
function enrichStart(record: ClaudeRecord, text: string): void {
  const { pattern, segs, pipes } = bashPattern(text);
  const script = scriptProfile(text);

  if (pattern) record.pattern = pattern;

  if (segs > 1) record.segs = segs;

  if (pipes > 0) record.pipes = pipes;

  if (script) record.script = script;
}

/** The size of what a tool returned. */
function enrichEnd(record: ClaudeRecord, input: HookPayload): void {
  const size = outputSize(input.tool_response);

  if (!size) return;

  record.out = size.out;

  if (size.err) record.err = size.err;

  if (size.lines) record.lines = size.lines;
}

/** The failure class of a failed call. */
function enrichFailure(record: ClaudeRecord, input: HookPayload, scope?: () => PathScope): void {
  const size = outputSize(input.error);

  if (size?.out) record.out = size.out;

  record.fail = failureClass(input.error ?? "", input.is_interrupt === true);

  // a Read of a missing file: say why, as a fixed class, so `history --by failures` shows which cause dominates
  if (scope && record.tool === "Read" && isNotFoundError(input.error)) {
    const missing = missingRead(record.tool, input.tool_input, scope);

    if (missing) record.fail += ` (${missing.cause})`;
  }
}

/** Add what a hook payload says about the call to its record: pattern and script on the start, size and failure class on the end. */
export function enrichCall(record: ClaudeRecord, input: HookPayload, scope?: () => PathScope): void {
  try {
    const text = input.tool_input?.command;

    if (record.tool === "Bash" && record.event === "PreToolUse" && isJsonString(text)) enrichStart(record, text);

    if (record.event === "PostToolUse") enrichEnd(record, input);

    if (record.event === "PostToolUseFailure") enrichFailure(record, input, scope);
  } catch {
    // history is best effort
  }
}
