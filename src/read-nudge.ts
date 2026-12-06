import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

/**
 * Advice, after the call, for a Bash command that only reads part of a file: `cat`, `head`, `tail` or `sed -n` on a file point to the
 * Read tool with an offset and a limit, and a `sed -n` on a file `rg` just searched points to `rg -C`. It never blocks: the hook adds
 * the text as context once the command has run. Pure over the command text (already data-free, from `shellView`) and an injected
 * store, and it imports nothing but node builtins, since the agent hook runs it on every tool call.
 *
 * It matches only a plain read of a named file. A pipeline that transforms the data, a redirect, `sed` edits (`-i`, `s///`), a
 * follow (`tail -f`) and a command with no file (`git log | head`) are left alone.
 */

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

const SPLIT = /\s*(?:&&|\|\||;|\n)\s*/;
const REDIRECT = /(?:^|\s)\d*>>?|<<|&>/;
const word = (w: string) => w.replace(/^(["'])(.*)\1$/, "$2");
const isFile = (w: string) => w !== "" && w !== "-" && !w.startsWith("-") && !/[$\x60*?{}]/.test(w);

function tokens(segment: string): string[] {
  return (segment.match(/"(?:[^"\\]|\\.)*"|'[^']*'|\S+/g) ?? []).map(word);
}

/** A sed script that only prints lines: `10,20p`, `5p`, `$p`, `1p;5p`. Returns the first line and the count when one range. */
function printScript(script: string): { from?: number; lines?: number } | undefined {
  const parts = script.split(";").map((p) => p.trim()).filter(Boolean);

  if (parts.length === 0 || !parts.every((p) => /^(?:\d+|\$)(?:,(?:\d+|\$))?p$/.test(p))) return undefined;
  const m = /^(\d+)(?:,(\d+))?p$/.exec(parts[0]!);

  if (parts.length !== 1 || !m) return {};

  return { from: Number(m[1]), lines: m[2] ? Number(m[2]) - Number(m[1]) + 1 : 1 };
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
      if (!a.includes("n")) return undefined;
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
  const files: string[] = [];

  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    const n = /^-n(\d+)$/.exec(a) ?? /^--lines=(\d+)$/.exec(a) ?? /^-(\d+)$/.exec(a);

    if (a === "-n" || a === "--lines") {
      const v = /^\+?(\d+)$/.exec(args[++i] ?? "");

      if (!v) return undefined;
      lines = Number(v[1]);
    } else if (n) lines = Number(n[1]);
    else if (/^-[fF]$|^--follow|^-c$|^--bytes|^-[a-zA-Z]*f/.test(a)) return undefined;
    else if (a.startsWith("-") && a !== "-q" && a !== "-v") return undefined;
    else if (!a.startsWith("-")) files.push(a);
  }

  if (files.length === 0 || !files.every(isFile)) return undefined;

  const read: FileRead = { kind, files, lines: lines ?? 10 };

  if (kind === ReadKind.Head) read.from = 1;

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

/** The files a `rg` or `grep` segment searches, when it names any (the first non-flag word is the pattern). */
export function searchOf(segment: string): Search | undefined {
  if (REDIRECT.test(segment)) return undefined;
  const [cmd, ...args] = tokens(segment.split("|")[0]!);
  const name = cmd?.slice(cmd.lastIndexOf("/") + 1);

  if (name !== "rg" && name !== "grep") return undefined;
  const positional: string[] = [];

  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;

    if (/^-[ABCgetmjf]$|^--(?:glob|type|regexp|max-count|context|after-context|before-context)$/.test(a)) i++;
    else if (!a.startsWith("-")) positional.push(a);
  }

  const files = positional.slice(1).filter(isFile);

  return files.length ? { files } : undefined;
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

const same = (a: string, b: string) => a.replace(/^\.\//, "") === b.replace(/^\.\//, "");

const first = (r: FileRead) => r.files[0]!;

/** The Read call that replaces `r`. */
function readAdvice(r: FileRead): string {
  const file = r.files.length > 1 ? "each file" : first(r);
  const call = (extra: string) => "Read " + (r.files.length > 1 ? "each file" : "`" + file + "`") + extra;

  switch (r.kind) {
    case ReadKind.Cat:
      return call(" with the Read tool (add offset and limit for a part)");
    case ReadKind.Head:
      return call(" with offset 1, limit " + (r.lines ?? 10));
    case ReadKind.Tail:
      return call(" with the Read tool: offset near the end, limit " + (r.lines ?? 10) + " (Read reports the line count)");
    case ReadKind.SedPrint:
      return r.from === undefined ? call(" with the Read tool (offset, limit)") : call(" with offset " + r.from + ", limit " + (r.lines ?? 1));
  }
}

const WHY = "Read takes offset and limit, shows line numbers and needs no shell round trip; `" + "rg -C <n>` returns the match with its context";

/** Advice for one Bash command, or undefined. `prior` are the files recent searches named; `searched` is filled with this command's. */
export function readNudge(view: string, prior: readonly string[], searched: Set<string> = new Set()): string | undefined {
  const advice: string[] = [];

  for (const segment of view.split(SPLIT)) {
    const search = searchOf(segment);

    if (search) {
      for (const f of search.files) searched.add(f);

      continue;
    }

    const read = fileRead(segment);

    if (!read) continue;
    const hit = read.kind === ReadKind.SedPrint ? read.files.find((f) => [...prior, ...searched].some((p) => same(p, f))) : undefined;

    if (hit) {
      const around = read.lines !== undefined ? Math.max(1, Math.ceil((read.lines - 1) / 2)) : 3;

      advice.push("`sed -n` on `" + hit + "` right after a search of it: add context to the search instead, `rg -n -C " + around + " <pattern> " + hit + "` (or -A/-B), which returns the match and its surroundings in one call (" + WHY + ")");
    } else advice.push("`" + read.kind + "` only reads " + (read.files.length > 1 ? "files" : "a file") + ": " + readAdvice(read) + " (" + WHY + "). Advice only; the command ran");
  }

  return advice.length ? advice.join(". ") : undefined;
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
  const searched = new Set<string>();
  const advice = readNudge(view, live.flatMap((s) => s.files), searched);

  if (searched.size > 0) {
    for (const f of pathsInOutput(stdout)) searched.add(f);
    live.push({ at: now, files: [...searched].slice(0, 40) });
  }

  if (searched.size > 0 || live.length !== state.searches.length) d.save({ searches: live.slice(-20) });

  return advice;
}

/** One small file per workspace under `dir`. A file that cannot be read or written means no advice, never an error. */
export function fileStore(dir: string, ws: string): Pick<ReadDeps, "load" | "save"> {
  const file = join(dir, ws + ".json");

  return {
    load: () => {
      try {
        // SAFETY: written by `save` below; a bad shape only skips the advice
        return JSON.parse(readFileSync(file, "utf8")) as ReadState;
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
