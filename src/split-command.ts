/** Splitting a shell command into the simple commands it runs, for the callers that must see every word (`rm`, `check` scope and the command catalogue). */

const START_HINT =
  'All work happens in a workspace: start one with the `start` tool (`overbridge start <repo> <id> --prompt "<the request>"`), or ' +
  'with `task` and `prompt` (`overbridge start <repo> --task <slug> --prompt "<the request>"`) when there is no item yet.';

const blocked = (what: string) => `the orchestrator only coordinates, so ${what} is not allowed here. ${START_HINT}`;

/** Redirections that cannot write a file: to another descriptor or to /dev/null. */
const SAFE_REDIRECT = /^>>?\s*(?:&\d|\/dev\/null(?![^\s;&|]))/;

export type Split = { segments: string[][] } | { reason: string };

interface Scan {
  segments: string[][];
  words: string[];
  word: string;
  inWord: boolean;
  quote: "'" | '"' | undefined;
  i: number;
}

const endWord = (s: Scan): void => {
  if (s.inWord) {
    s.words.push(s.word);
  }

  s.word = "";
  s.inWord = false;
};

const endSegment = (s: Scan): void => {
  endWord(s);

  if (s.words.length) {
    s.segments.push(s.words);
  }

  s.words = [];
};

const addChar = (s: Scan, c: string): void => {
  s.word += c;
  s.inWord = true;
};

/** One character inside single quotes: everything is literal until the closing quote. */
const stepSingleQuoted = (s: Scan, c: string): void => {
  if (c === "'") {
    s.quote = undefined;
  } else {
    s.word += c;
  }
};

/** One character inside double quotes; a backslash escapes the next one. */
const stepDoubleQuoted = (s: Scan, cmd: string, c: string, next: string | undefined): void => {
  if (c === '"') {
    s.quote = undefined;
  } else if (c === "\\" && next !== undefined) {
    s.word += cmd[++s.i];
  } else {
    s.word += c;
  }
};

/** A `<`: input redirection ends the word; `<>` opens a file for writing. */
const stepLess = (s: Scan, next: string | undefined): string | undefined => {
  if (next === ">") return blocked("redirection");

  endWord(s);

  return undefined;
};

/** A `>`: only redirection to another descriptor or /dev/null is allowed. */
const stepGreater = (s: Scan, cmd: string): string | undefined => {
  const safe = SAFE_REDIRECT.exec(cmd.slice(s.i));

  if (!safe) return blocked("redirection to a file");

  // the `2` of `2>&1` names a descriptor, not an argument
  if (s.inWord && /^\d$/.test(s.word)) {
    s.word = "";
    s.inWord = false;
  }

  endWord(s);
  s.i += safe[0].length - 1;

  return undefined;
};

/** A command separator: ends the segment, and `&&` or `||` is one separator. */
const stepSeparator = (s: Scan, c: string, next: string | undefined): void => {
  endSegment(s);

  if ((c === "|" || c === "&") && next === c) {
    s.i++;
  }
};

/** One character outside quotes. Returns the refusal reason, if any. */
const stepUnquoted = (s: Scan, cmd: string, c: string, next: string | undefined): string | undefined => {
  if (c === "<" || c === ">") {
    if (next === "(") return blocked("process substitution");

    return c === "<" ? stepLess(s, next) : stepGreater(s, cmd);
  }

  if (c === "'" || c === '"') {
    s.quote = c;
    s.inWord = true;
  } else if (c === "\\" && next !== undefined) {
    addChar(s, cmd[++s.i]!);
  } else if (c === ";" || c === "|" || c === "&" || c === "\n") {
    stepSeparator(s, c, next);
  } else if (/\s/.test(c)) {
    endWord(s);
  } else {
    addChar(s, c);
  }

  return undefined;
};

/** Advance the scan by one character (or one escape or redirect). Returns the refusal reason, if any. */
const step = (s: Scan, cmd: string): string | undefined => {
  const c = cmd[s.i]!;
  const next = cmd[s.i + 1];

  if (s.quote === "'") {
    stepSingleQuoted(s, c);

    return undefined;
  }

  if (c === "`" || (c === "$" && next === "(")) {
    return blocked("command substitution");
  }

  if (s.quote === '"') {
    stepDoubleQuoted(s, cmd, c, next);

    return undefined;
  }

  return stepUnquoted(s, cmd, c, next);
};

/**
 * Split a shell command into simple commands (on `;`, `&&`, `||`, `|`, `&` and newlines), each a list of words
 * with quotes removed. Refuses what a word list cannot show safely: command or process substitution, and
 * redirection that could write a file.
 */
export function splitCommand(cmd: string): Split {
  const s: Scan = { segments: [], words: [], word: "", inWord: false, quote: undefined, i: 0 };

  for (; s.i < cmd.length; s.i++) {
    const reason = step(s, cmd);

    if (reason !== undefined) return { reason };
  }

  if (s.quote) {
    return { reason: blocked("an unterminated quote") };
  }

  endSegment(s);

  return { segments: s.segments };
}
