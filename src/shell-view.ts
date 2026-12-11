/**
 * What the guard's text rules should read of a shell command: the command with the text that is only data taken out.
 * Heredoc bodies, `-m`/`--body`/`--title` values and `echo`/`printf` strings are prose, code or commit messages, so a
 * path-looking or command-looking word in them (`'../tokens'` in a TypeScript heredoc, `overbridge rm` in a commit message) is
 * not something the command runs. Pure, with no imports.
 *
 * It only removes text it can prove is data and fails closed otherwise: a heredoc with no terminator, one fed to a shell
 * (`bash <<EOF` runs its body), or a quote the scan cannot pair stays in the text. A command substitution inside a removed
 * quoted string is kept, since it runs.
 */

/** Words whose heredoc body runs as commands, so it stays visible. */
const CODE_RECEIVERS = new Set(["sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "eval", "source", "."]);

/** A pipe into a stage that runs what it reads, so text piped there is code. */
const CODE_PIPE = new RegExp(String.raw`\|(?!\|)\s*(?:\S*\/)?(?:${[...CODE_RECEIVERS].filter((w) => w !== ".").join("|")}|xargs|env|sudo|doas|ssh|exec)\b`);

/** Flags whose quoted value is text for a person (a commit message, a PR body), never a command. */
const DATA_FLAGS = String.raw`(?<![\w-])(?:-m|--message|--body|--title|--comment|--notes|--description|--subject|--why|--diff)`;

const QUOTED = String.raw`"(?:[^"\\]|\\[\s\S])*"|'[^']*'`;

const SUBSTITUTION = /\$\((?:[^()]|\([^()]*\))*\)|`[^`]*`/g;

const basename = (w: string) => w.slice(w.lastIndexOf("/") + 1);

/** Whether text before a `<<` hands its heredoc to something that executes it. An unclear receiver counts as one, so the body stays visible. */
function receivesCode(before: string, after: string): boolean {
  if (CODE_PIPE.test(after)) return true;

  const last = before.split(/[;&|(\x60]|\$\(/).at(-1) ?? "";
  const words = last.trim().split(/\s+/).filter((w) => w !== "" && !/^\w+=/.test(w));

  return words.length === 0 || words.some((w) => CODE_RECEIVERS.has(basename(w.replace(/^['"]|['"]$/g, ""))));
}

/** Whether `prefix` ends inside an open quote, where a `<<` is text. */
function insideQuote(prefix: string): boolean {
  // a command substitution opens a fresh quoting context: `"$(cat <<EOF` is a heredoc, not text
  const sub = Math.max(prefix.lastIndexOf("$("), prefix.lastIndexOf("\x60"));
  const bare = (sub < 0 ? prefix : prefix.slice(sub + 1)).replace(/\\./g, "");

  return (bare.match(/'/g)?.length ?? 0) % 2 === 1 || (bare.match(/"/g)?.length ?? 0) % 2 === 1;
}

/** The line index of the terminator `word` at or after `from`, or -1. A `<<-` heredoc ignores leading tabs. */
function terminatorAt(lines: readonly string[], from: number, word: string, tabs: boolean): number {
  for (let i = from; i < lines.length; i++) {
    const line = tabs ? lines[i]!.replace(/^\t+/, "") : lines[i]!;

    if (line === word) return i;
  }

  return -1;
}

/** `cmd` with the bodies of heredocs that feed data (`cat`, `python3 -`, `git commit -F -`) removed; the terminator line stays. */
export function stripHeredocs(cmd: string): string {
  const lines = cmd.split("\n");
  const out: string[] = [];

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!;

    out.push(line);

    let next = i + 1;
    let stop = false;

    for (const op of line.matchAll(/(?<!<)<<(-?)\s*(?:'([^']*)'|"([^"]*)"|\\?([A-Za-z_]\w*))/g)) {
      const before = line.slice(0, op.index);

      // quote state runs across lines: an earlier open quote makes this << text
      if (insideQuote([...out.slice(0, -1), before].join("\n"))) continue;

      const word = op[2] ?? op[3] ?? op[4] ?? "";
      const end = terminatorAt(lines, next, word, op[1] === "-");

      if (end < 0) {
        stop = true;
        break;
      }

      if (receivesCode(before, line.slice(op.index + op[0].length))) out.push(...lines.slice(next, end));

      out.push(lines[end]!);
      next = end + 1;
    }

    if (stop) {
      out.push(...lines.slice(i + 1));

      break;
    }

    i = next - 1;
  }

  return out.join("\n");
}

/** A quoted string with its text gone but any command substitution kept, since that runs. */
function blank(span: string): string {
  if (span.startsWith("'")) return "''";

  return `"${(span.match(SUBSTITUTION) ?? []).join(" ")}"`;
}

/**
 * The first message flag (`-m`, `--body`, `--title`...) whose double-quoted value holds a backtick pair, or undefined. The shell runs
 * what is between backticks, so Markdown code spans in `--body "uses \`foo\`"` execute `foo` and paste its output into the text. An
 * escaped backtick, a single-quoted value, a `$(...)` (the `$(cat <<'EOF'` form) and a heredoc body are fine.
 */
export function backtickedData(cmd: string): string | undefined {
  const quoted = new RegExp(String.raw`(${DATA_FLAGS})(?:=|\s+)"((?:[^"\\]|\\[\s\S])*)"`, "g");

  for (const m of stripHeredocs(cmd).matchAll(quoted)) if (/\x60[^\x60]*\x60/.test(m[2]!.replace(/\\[\s\S]/g, ""))) return m[1];

  return undefined;
}

/** `cmd` read as the guard's text rules should: heredoc data bodies, message flags' values and `echo`/`printf` strings removed. */
export function shellView(cmd: string): string {
  const flagged = new RegExp(String.raw`(${DATA_FLAGS}(?:=|\s+))(${QUOTED})`, "g");
  const printed = new RegExp(String.raw`((?:^|[;&|\n(]\s*)(?:echo|printf)\b)([^;&|\n]*)(${CODE_PIPE.source})?`, "g");

  return stripHeredocs(cmd)
    .replace(flagged, (_all, flag: string, span: string) => flag + blank(span))
    .replace(printed, (all, head: string, rest: string, piped?: string) =>
      piped === undefined ? head + rest.replace(new RegExp(QUOTED, "g"), blank) : all, // text piped to a shell runs
    );
}

/** The folder a leading `cd` in one simple command moves to, as written, or undefined for no `cd`, an option-only one or a target that expands (`$X`, `*`, `-`). */
export function cdTarget(piece: string): string | undefined {
  const m = /^\s*cd\s+(?:--\s+)?("[^"]*"|'[^']*'|[^\s;&|]+)\s*$/.exec(piece);

  if (!m) return undefined;

  const target = m[1]!.replace(/^(["'])(.*)\1$/, "$2");

  return target === "" || target === "-" || /[$\x60*?{}]/.test(target) ? undefined : target;
}

/** Words after which a quoted string is itself a command line, so its paths count. */
const SCRIPT_CARRIER = /^(?:-[A-Za-z]*c|--run|--command|eval|exec)$/;

/**
 * `view` for the path scan only: a quoted phrase (a search pattern, a sed or perl script, a message) is no path, so it is blanked.
 * Kept: a string with no space (`"../x"`), one that starts like a path (`"/a b/c"`), the script after `-c`, `--run` or `eval`, and any
 * command substitution inside it.
 */
export function pathView(view: string): string {
  return view.replace(new RegExp(QUOTED, "g"), (span: string, offset: number) => {
    const inner = span.slice(1, -1);

    const first = inner.trim().split(/\s+/)[0] ?? "";

    if (!/\s/.test(inner) || /^(?:~|\/)/.test(first) || /(?:^|\/)\.\.(?:\/|$)/.test(first)) return span;

    // a phrase piped into a shell runs
    if (new RegExp(String.raw`^[^;&|\n]*${CODE_PIPE.source}`).test(view.slice(offset + span.length))) return span;

    const previous = view.slice(0, offset).trimEnd().split(/\s+/).at(-1) ?? "";

    return SCRIPT_CARRIER.test(previous) ? span : blank(span);
  });
}
