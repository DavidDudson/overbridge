import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join, posix } from "node:path";
import { cdTarget } from "./shell-view";

/**
 * After-the-call advice for a Bash command that only reads part of a named file: Read with offset and limit, or `rg -C` after a
 * search of the same file. Never blocks. Pure over `shellView` text and an injected store; node builtins only, since the hook runs it.
 */

/** What `head` and `tail` print with no count. */
const DEFAULT_LINES = 10;

/** `rg -C` radius when the `sed -n` range is unknown. */
const DEFAULT_CONTEXT = 3;

/** rg/grep flags that take a value, so the value is not the pattern or a file. */
const VALUE_FLAGS = new Set(["-A", "-B", "-C", "-g", "-e", "-t", "-m", "-j", "-f", "--glob", "--type", "--regexp", "--max-count", "--context", "--after-context", "--before-context"]);

/** A word the shell would expand or run, so it is no plain file name. */
const SHELL_SYNTAX = /[$\x60*?{}]/;

export const ReadKind = { Cat: "cat", Head: "head", Tail: "tail", SedPrint: "sed -n" } as const;

export type ReadKind = (typeof ReadKind)[keyof typeof ReadKind];

export interface FileRead {
  kind: ReadKind;
  files: string[];
  /** 1-based first line, when the command names one. */
  from?: number;
  /** Lines wanted, when the command names a count. */
  lines?: number;
}

/** A command that searches files: the files it named, to match a later `sed -n` on one of them. */
export interface Search {
  files: string[];
}

const REDIRECT = /[<>&]/;
const word = (w: string) => w.replace(/^(["'])([\s\S]*)\1$/, "$2");
const isFile = (w: string) => w !== "" && w !== "-" && !w.startsWith("-") && !SHELL_SYNTAX.test(w);

function tokens(segment: string): string[] {
  return (segment.match(/"(?:[^"\\]|\\.)*"|'[^']*'|\S+/g) ?? []).map(word);
}

/** A sed script that only prints lines: `10,20p`, `5p`, `$p`, `1p;5p`. Returns the first line and the count when one range. */
function printScript(script: string): { from?: number; lines?: number } | undefined {
  const parts = script.split(";").map((p) => p.trim()).filter(Boolean);

  if (parts.length === 0 || !parts.every((p) => /^(?:\d+|\$)(?:,(?:\d+|\$))?p$/.test(p))) return undefined;
  const m = /^(\d+)(?:,(\d+))?p$/.exec(parts[0]!);

  if (parts.length !== 1 || !m) return {};

  const lines = m[2] ? Number(m[2]) - Number(m[1]) + 1 : 1;

  // a reversed range prints one line
  return { from: Number(m[1]), lines: Math.max(1, lines) };
}

function sedRead(args: string[]): FileRead | undefined {
  let quiet = false;
  let script: string | undefined;
  const rest: string[] = [];

  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;

    if (a === "-n" || a === "--quiet" || a === "--silent") quiet = true;
    else if (/^-[a-zA-Z]*i/.test(a) || a === "--in-place" || a.startsWith("--in-place=") || a === "-f" || a === "-e" || a === "-s") return undefined;
    else if (/^-[a-zA-Z]+$/.test(a)) {
      // -n combined with other flags that do not edit, such as -nE
      if (!a.includes("n") || /[ef]/.test(a)) return undefined;
      quiet = true;
    } else if (a.startsWith("-")) return undefined;
    else if (script === undefined) script = a;
    else rest.push(a);
  }

  const files = rest.filter(isFile);

  if (!quiet || script === undefined || files.length === 0 || files.length !== rest.length) return undefined;
  const range = printScript(script);

  return range ? { kind: ReadKind.SedPrint, files, ...range } : undefined;
}

function headTail(kind: ReadKind, args: string[]): FileRead | undefined {
  let lines: number | undefined;
  let from: number | undefined;
  const files: string[] = [];

  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    const n = /^-n(\d+)$/.exec(a) ?? /^--lines=(\d+)$/.exec(a) ?? /^-(\d+)$/.exec(a);

    if (a === "-n" || a === "--lines") {
      const v = /^(\+?)(\d+)$/.exec(args[++i] ?? "");

      if (!v) return undefined;

      // `tail -n +N` starts at line N
      if (v[1] && kind === ReadKind.Tail) from = Number(v[2]);
      else lines = Number(v[2]);
    } else if (n) lines = Number(n[1]);
    else if (/^-[fF]$|^--follow|^-c$|^--bytes|^-[a-zA-Z]*f/.test(a)) return undefined;
    else if (a.startsWith("-") && a !== "-q" && a !== "-v") return undefined;
    else if (!a.startsWith("-")) files.push(a);
  }

  if (files.length === 0 || !files.every(isFile)) return undefined;

  const read: FileRead = { kind, files };

  if (from === undefined) read.lines = lines ?? DEFAULT_LINES;

  if (kind === ReadKind.Head) read.from = 1;
  else if (from !== undefined) read.from = from;

  return read;
}

/** The plain file read one simple command (no pipes) makes, or undefined. */
export function fileRead(segment: string): FileRead | undefined {
  if (REDIRECT.test(segment) || /[|]/.test(segment)) return undefined;
  const [cmd, ...args] = tokens(segment);
  const name = cmd?.slice(cmd.lastIndexOf("/") + 1);

  switch (name) {
    case "cat": {
      const flags = args.filter((a) => a.startsWith("-"));
      const files = args.filter((a) => !a.startsWith("-"));

      return files.length > 0 && files.every(isFile) && flags.every((f) => /^-[nbsAET]+$/.test(f)) ? { kind: ReadKind.Cat, files } : undefined;
    }

    case "head":
      return headTail(ReadKind.Head, args);
    case "tail":
      return headTail(ReadKind.Tail, args);
    case "sed":
      return sedRead(args);
    default:
      return undefined;
  }
}

/** The files a `rg` or `grep` segment names (the first non-flag word is the pattern); none for a search of the working directory. */
export function searchOf(segment: string): Search | undefined {
  if (REDIRECT.test(segment)) return undefined;
  const [cmd, ...args] = tokens(segment.split("|")[0]!);
  const name = cmd?.slice(cmd.lastIndexOf("/") + 1);

  if (name !== "rg" && name !== "grep") return undefined;
  const positional: string[] = [];
  // `-e`/`-f` give the pattern, so every positional word is a file
  let patternGiven = false;

  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;

    if (VALUE_FLAGS.has(a)) {
      if (a === "-e" || a === "-f" || a === "--regexp") patternGiven = true;
      i++;
    } else if (!a.startsWith("-")) positional.push(a);
  }

  const files = positional.slice(patternGiven ? 0 : 1).filter(isFile);

  return { files };
}

/** The files a search's output named, from `path:line:text` lines. */
export function pathsInOutput(stdout: string): string[] {
  const out = new Set<string>();

  for (const line of stdout.split("\n").slice(0, 200)) {
    const m = /^([^\s:]+):\d+[:-]/.exec(line);

    if (m) out.add(m[1]!);

    if (out.size >= 20) break;
  }

  return [...out];
}


const SHELLS = new Set(["bash", "sh", "zsh"]);

/** The script a `bash -c '...'` (or `sh`, `zsh`, `-lc`) segment runs, or undefined when the segment is no such wrapper. */
export function wrappedScript(segment: string): string | undefined {
  const [cmd, flag, script, ...extra] = tokens(segment);
  const name = cmd?.slice(cmd.lastIndexOf("/") + 1);

  // anything after the script (a redirect, a pipe, `$0` and arguments) is context the unwrapped script would lose
  return extra.length === 0 && name !== undefined && SHELLS.has(name) && flag !== undefined && /^-[a-z]*c$/.test(flag) && script ? script : undefined;
}

const WRAPPER_WHY = "a `bash -c` wrapper adds nothing: Bash and the REPL's `$` run pipes, `&&` and `cd` themselves, and `$`'s `.cwd(dir)` sets the folder";

const SLEEP_WHY = "a sleep holds the call open and polls blind";

const ADVICE_ONLY = "Advice only; the command ran";

/** A sleep shorter than this many time units is pacing, not a poll. */
const MIN_SLEEP_UNITS = 1;

/** A `python3 -c` or `python3 -` (script on stdin) segment. */
const PYTHON_INLINE = /^python3?\s+(?:-c\b|-(?:\s|$))/;

/** Advice for a segment that is a habit with a native answer, not a file read: a sleep poll, an inline python script, `gh run view` logs. */
export function habitAdvice(segment: string): string | undefined {
  const seg = segment.replace(/^(?:do|then|else)\s+/, "");
  const sleep = /^sleep\s+(\d+(?:\.\d+)?)[smh]?(?:\s|$)/.exec(seg);

  if (sleep && Number(sleep[1]) >= MIN_SLEEP_UNITS)
    return "`sleep` in a Bash call: " + SLEEP_WHY + ". Wait for a result with `Monitor` (a bounded loop over `overbridge pr-checks`), run the work in the background, or in a REPL use `await sleep(ms)`. " + ADVICE_ONLY;

  if (PYTHON_INLINE.test(seg))
    return "inline `python3`: to change a file use the Edit tool (several exact-string edits in one call) or `edit(path, [[old, new], ...])` in a REPL, which fail on zero or several matches; to read JSON use `jq`. " + ADVICE_ONLY;

  if (/^gh\s+api\b/.test(seg) && /reviewThreads|pulls\/[^\s/]+\/(?:reviews|comments)/.test(seg))
    return "reading a PR's review threads or reviews with `gh api`: `overbridge pr context [--pr n]` returns unresolved threads (id, author, bot, text, path, line), reviews, failing checks and conflict facts from the server's cache in one call (`fresh` re-reads GitHub). " + ADVICE_ONLY;

  if (/^git\s+status\b/.test(seg) && /\s(?:-[a-z]*s[a-z]*|--short|--porcelain)(?:\s|$)/.test(seg))
    return "`git status --short`: the `status` tool (`mcp__overbridge__status {}`) lists `dirty` and, for a dirty worktree, `changed` (porcelain lines) with the claim, head and PR. " + ADVICE_ONLY;

  const run = /^gh\s+run\s+view\b(.*)$/.exec(seg);

  if (run && /--log(?:-failed)?\b/.test(run[1]!))
    return "`gh run view --log` prints every line of every job: `overbridge ci logs [--pr n | --run id] --failed --tail 80` returns the failing step's end. " + ADVICE_ONLY;

  return run && /--json\b/.test(run[1]!) ? "polling `gh run view --json` per run: `overbridge pr-checks` reads every check of a PR from the server's batch (no per-run `gh` call). " + ADVICE_ONLY : undefined;
}

/** The Read call that replaces `r`. */
function readAdvice(r: FileRead): string {
  const target = r.files.length > 1 ? "each file" : "`" + r.files[0]! + "`";

  switch (r.kind) {
    case ReadKind.Cat:
      return "Read " + target + " with the Read tool (add offset and limit for a part)";
    case ReadKind.Head:
      return "Read " + target + " with offset 1, limit " + r.lines!;
    case ReadKind.Tail:
      return r.from !== undefined ? "Read " + target + " with offset " + r.from : "Read " + target + " with the Read tool: offset near the end, limit " + r.lines! + " (Read reports the line count)";
    case ReadKind.SedPrint:
      return r.from === undefined ? "Read " + target + " with the Read tool (offset, limit)" : "Read " + target + " with offset " + r.from + ", limit " + (r.lines ?? 1);
  }
}

const READ_WHY = "Read takes offset and limit, shows line numbers and needs no shell round trip";

const RG_WHY = "rg -C returns the match with its surroundings in one call";

/** The `rg -C` radius that covers a `sed -n` range: half the range each side. */
const contextAround = (lines?: number): number => (lines === undefined ? DEFAULT_CONTEXT : Math.max(1, Math.ceil((lines - 1) / 2)));

/** `cmd` cut at the separators (`&&`, `||`, `;`, newline) that sit outside quotes; a single `|` stays, so a pipeline is one segment. */
export function segments(cmd: string): string[] {
  const out: string[] = [];
  let quote = "";
  let cur = "";

  for (let i = 0; i < cmd.length; i++) {
    const ch = cmd[i]!;

    if (quote) {
      if (ch === "\\" && quote === '"') cur += ch + (cmd[++i] ?? "");
      else {
        if (ch === quote) quote = "";
        cur += ch;
      }
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      cur += ch;
    } else if (ch === ";" || ch === "\n" || (ch === "&" && cmd[i + 1] === "&") || (ch === "|" && cmd[i + 1] === "|")) {
      out.push(cur);
      cur = "";

      if (ch === "&" || ch === "|") i++;
    } else cur += ch;
  }

  out.push(cur);

  return out.flatMap((s) => (s.trim() ? [s.trim()] : []));
}

/** `file` as the command's directory `dir` sees it, so the same text in two directories is two files. */
const placed = (dir: string, file: string): string => posix.normalize(file.startsWith("/") ? file : posix.join(dir || ".", file));

/** What one command did: the advice for its plain reads, and whether (and where) it searched. */
export interface Scan {
  advice?: string;
  /** Files this command's searches named or printed, placed in the directory each ran in. */
  searched: Set<string>;
  ran: boolean;
}

/**
 * Scan one Bash command (`view` as `shellView` reads it). `prior` are the files recent searches covered; `output` the paths the
 * command's output printed, which count for any read after its first search.
 */
export function scan(view: string, prior: readonly string[], output: readonly string[] = []): Scan {
  const advice: string[] = [];
  const searched = new Set<string>();
  let ran = false;
  let sawWrapper = false;

  /** Scan `list` starting in `start`; a wrapper's script runs in its own copy of the directory, so a `cd` inside it never reaches the outer commands. */
  const walk = (list: string[], start: string): void => {
    let dir = start;

    for (const segment of list) {
      const inner = wrappedScript(segment);

      if (inner !== undefined) {
        walk(segments(inner), dir);
        sawWrapper = true;

        continue;
      }

      const cd = cdTarget(segment);

      if (cd !== undefined) {
        dir = placed(dir, cd);

        continue;
      }

      const search = searchOf(segment);

      if (search) {
        ran = true;

        for (const f of [...search.files, ...output]) searched.add(placed(dir, f));

        continue;
      }

      const habit = habitAdvice(segment);

      if (habit) {
        advice.push(habit);

        continue;
      }

      const read = fileRead(segment);

      if (!read) continue;
      const hit = read.kind === ReadKind.SedPrint ? read.files.find((f) => [...prior, ...searched].includes(placed(dir, f))) : undefined;

      if (hit) {
        advice.push("`sed -n` on `" + hit + "` right after a search of it: add context to the search instead, `rg -n -C " + contextAround(read.lines) + " <pattern> " + hit + "` (or -A/-B) (" + RG_WHY + ")");
      } else advice.push("`" + read.kind + "` only reads " + (read.files.length > 1 ? "files" : "a file") + ": " + readAdvice(read) + " (" + READ_WHY + "). " + ADVICE_ONLY);
    }
  };

  walk(segments(view), "");

  const result: Scan = { searched, ran };

  if (advice.length) result.advice = advice.join(". ") + (sawWrapper ? ". Also drop the wrapper: " + WRAPPER_WHY : "");

  return result;
}

const trimSlash = (dir: string): string => (dir.length > 1 ? dir.replace(/\/+$/, "") : dir);

export function cdAdvice(view: string, cwd: string): string | undefined {
  const [first, ...rest] = segments(view);
  const target = first === undefined ? undefined : cdTarget(first);

  if (target === undefined || rest.length === 0 || !cwd.startsWith("/")) {
    return undefined;
  }

  const here = trimSlash(posix.normalize(cwd));
  const dir = trimSlash(posix.normalize(target.startsWith("/") ? target : posix.join(here, target)));

  if (dir !== here) {
    return undefined;
  }

  return (
    "`cd " + target + "` is this session's start folder, where Bash and the REPL's `$` already run. " +
    "Drop the `cd`, and in a REPL drop `.cwd(...)` for this folder too, since `$` turns it into this `cd` prefix. " +
    "For another folder, give the tool the path instead: `git -C <dir>`, `overbridge check <repo> --dir <path>`, `rg <pattern> <path>`. " +
    ADVICE_ONLY
  );
}

/** Advice for one Bash command, or undefined. */
export function readNudge(view: string, prior: readonly string[], output: readonly string[] = []): string | undefined {
  return scan(view, prior, output).advice;
}

/** What the hook remembers of a workspace's recent searches. */
export interface ReadState {
  searches: { at: number; files: string[] }[];
}

export interface ReadDeps {
  load: () => ReadState | undefined;
  save: (s: ReadState) => void;
  now: () => number;
  windowMs: number;
}

/**
 * The hook's whole decision for one finished Bash command: `view` is the command with its data dropped, `stdout` its output (a
 * search's output names more files than its arguments do). Records this command's searches and returns the advice, if any.
 */
export function readAdviceFor(view: string, stdout: string, d: ReadDeps): string | undefined {
  const now = d.now();
  const state = d.load() ?? { searches: [] };
  const live = state.searches.filter((s) => now - s.at <= d.windowMs);
  const { advice, searched, ran } = scan(view, live.flatMap((s) => s.files), pathsInOutput(stdout));

  if (ran) live.push({ at: now, files: [...searched].slice(0, 40) });

  if (ran || live.length !== state.searches.length) d.save({ searches: live.slice(-20) });

  return advice;
}

/** How long a search stays in mind for a `sed -n` on the same file. */
const WINDOW_MS = 5 * 60_000;

/**
 * What the agent hook calls for a finished Bash command (`view` as `shellView` reads it): the advice text, or undefined. Off when
 * `OVERBRIDGE_NO_READ_NUDGE` is set, so a noisy rule can be silenced without a new build.
 */
export function hookAdvice(view: string, stdout: string, metaDir: string, ws: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  const read = env.OVERBRIDGE_NO_READ_NUDGE ? undefined : readAdviceFor(view, stdout, { ...readNudgeStore(join(metaDir, "read-nudge"), ws), now: Date.now, windowMs: WINDOW_MS });
  const advice = [cdHookAdvice(view, env), read].filter((a) => a !== undefined);

  return advice.length ? advice.join("\n") : undefined;
}

export function cdHookAdvice(view: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  return env.OVERBRIDGE_NO_CD_NUDGE ? undefined : cdAdvice(view, env.CLAUDE_PROJECT_DIR ?? "");
}

/** One small file per workspace under `dir`. A file that cannot be read or written means no advice, never an error. */
export function readNudgeStore(dir: string, ws: string): Pick<ReadDeps, "load" | "save"> {
  const file = join(dir, ws + ".json");

  return {
    load: () => {
      try {
        // SAFETY: written by `save` below; the shape is checked next, so a file of another shape is read as none and rewritten
        const state = JSON.parse(readFileSync(file, "utf8")) as Partial<ReadState> | null;

        // SAFETY: `searches` is an array; its entries are only read through optional-safe filters in `readAdviceFor`
        return Array.isArray(state?.searches) ? (state as ReadState) : undefined;
      } catch {
        return undefined;
      }
    },
    save: (s) => {
      try {
        mkdirSync(dirname(file), { recursive: true });
        const tmp = file + "." + process.pid;

        writeFileSync(tmp, JSON.stringify(s));
        renameSync(tmp, file);
      } catch {
        // best effort
      }
    },
  };
}
