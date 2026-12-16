/** Splitting a shell command into the simple commands it runs, for the callers that must see every word (`rm`, `check` scope and the command catalogue). */

const START_HINT =
  'All work happens in a workspace: start one with the `start` tool (`overbridge start <repo> <id> --prompt "<the request>"`), or ' +
  'with `task` and `prompt` (`overbridge start <repo> --task <slug> --prompt "<the request>"`) when there is no item yet.';

const blocked = (what: string) => `the orchestrator only coordinates, so ${what} is not allowed here. ${START_HINT}`;

/** Redirections that cannot write a file: to another descriptor or to /dev/null. */
const SAFE_REDIRECT = /^>>?\s*(?:&\d|\/dev\/null(?![^\s;&|]))/;

export type Split = { segments: string[][] } | { reason: string };

/**
 * Split a shell command into simple commands (on `;`, `&&`, `||`, `|`, `&` and newlines), each a list of words
 * with quotes removed. Refuses what a word list cannot show safely: command or process substitution, and
 * redirection that could write a file.
 */
export function splitCommand(cmd: string): Split {
  const segments: string[][] = [];
  let words: string[] = [];
  let word = "";
  let inWord = false;
  let quote: "'" | '"' | undefined;

  const endWord = () => {
    if (inWord) {
      words.push(word);
    }

    word = "";
    inWord = false;
  };

  const endSegment = () => {
    endWord();

    if (words.length) {
      segments.push(words);
    }

    words = [];
  };

  for (let i = 0; i < cmd.length; i++) {
    const c = cmd[i]!;
    const next = cmd[i + 1];

    if (quote === "'") {
      if (c === "'") {
        quote = undefined;
      } else {
        word += c;
      }

      continue;
    }

    if (c === "`" || (c === "$" && next === "(")) {
      return { reason: blocked("command substitution") };
    }

    if (quote === '"') {
      if (c === '"') {
        quote = undefined;
      } else if (c === "\\" && next !== undefined) {
        word += cmd[++i];
      } else {
        word += c;
      }

      continue;
    }

    if (c === "'" || c === '"') {
      quote = c;
      inWord = true;
    } else if (c === "\\" && next !== undefined) {
      word += cmd[++i];
      inWord = true;
    } else if ((c === "<" || c === ">") && next === "(") {
      return { reason: blocked("process substitution") };
    } else if (c === "<") {
      if (next === ">") {
        return { reason: blocked("redirection") };
      }

      endWord();
    } else if (c === ">") {
      const safe = SAFE_REDIRECT.exec(cmd.slice(i));

      if (!safe) {
        return { reason: blocked("redirection to a file") };
      }

      // the `2` of `2>&1` names a descriptor, not an argument
      if (inWord && /^\d$/.test(word)) {
        word = "";
        inWord = false;
      }

      endWord();
      i += safe[0].length - 1;
    } else if (c === ";" || c === "|" || c === "&" || c === "\n") {
      endSegment();

      if ((c === "|" || c === "&") && next === c) {
        i++;
      }
    } else if (/\s/.test(c)) {
      endWord();
    } else {
      word += c;
      inWord = true;
    }
  }

  if (quote) {
    return { reason: blocked("an unterminated quote") };
  }

  endSegment();

  return { segments };
}
