/**
 * Pure rules behind the focused diff's cross-block noise kinds (renames, threaded edits, modifiers, mirrors, docs).
 * They read the changed tokens difftastic reports (text plus grammar class), so no lexer or pattern guesses what
 * a word is. Each rule answers one question and never guesses: undefined or false means "show it".
 */

/** One changed token as difftastic reports it: its text and grammar class (`normal`, `keyword`, `string`, `comment`, `type`, `delimiter`). */
export interface Token {
  text: string;
  kind: string;
}

const isWordChar = (c: string) => (c >= "a" && c <= "z") || (c >= "A" && c <= "Z") || (c >= "0" && c <= "9") || c === "_" || c === "$";

/** A name: word characters only, not starting with a digit. */
export const isIdent = (s: string) => s.length > 0 && !(s[0]! >= "0" && s[0]! <= "9") && [...s].every(isWordChar);

const NAME_KINDS = new Set(["normal", "type"]);

/** Words that carry meaning on their own: swapping one for another is never "just a rename". */
const RESERVED = new Set(["true", "false", "null", "undefined", "this", "self", "super", "None", "True", "False"]);

/** The identifier pairs (old → new) by which a block's tokens differ; undefined unless that is all that differs. */
export function renamePairs(removed: readonly Token[], added: readonly Token[]): Map<string, string> | undefined {
  if (!removed.length || removed.length !== added.length) return undefined;

  const pairs = new Map<string, string>();

  for (const [i, from] of removed.entries()) {
    const to = added[i]!;

    if (!NAME_KINDS.has(from.kind) || !NAME_KINDS.has(to.kind) || !isIdent(from.text) || !isIdent(to.text) || RESERVED.has(from.text) || RESERVED.has(to.text) || from.text === to.text) return undefined;

    if (pairs.has(from.text) && pairs.get(from.text) !== to.text) return undefined;

    pairs.set(from.text, to.text);
  }

  return pairs;
}

/** Keywords that change only what the type checker or the module graph sees. */
const MODIFIERS = new Set(["export", "readonly", "declare", "override"]);

/** True when the block only adds or only removes modifier keywords. */
export function modifiersOnly(removed: readonly Token[], added: readonly Token[]): boolean {
  const run = removed.length ? removed : added;

  return (!removed.length || !added.length) && run.length > 0 && run.every((t) => t.kind === "keyword" && MODIFIERS.has(t.text));
}

/**
 * A pure insertion or deletion within lines that otherwise stay (a new argument at a call site): `+, target`.
 * The run must name or hold something, since a lone comma or bracket says nothing.
 */
export function threadedKey(removed: readonly Token[], added: readonly Token[], paired: boolean): string | undefined {
  if (!paired || (removed.length > 0) === (added.length > 0)) return undefined;

  const run = removed.length ? removed : added;

  if (!run.some((t) => t.kind === "normal" || t.kind === "string" || t.kind === "type")) return undefined;

  return `${added.length ? "+" : "-"}${run.map((t) => t.text).join(" ")}`;
}

/** Keys that describe any field, so a schema line carrying only these says nothing about which setting it is. */
const GENERIC = new Set(["description", "type", "default", "items", "properties", "required", "enum", "minimum", "maximum", "minlength", "maxlength", "pattern", "format", "title", "additionalproperties", "oneof", "anyof", "allof", "const", "examples", "string", "integer", "number", "boolean", "array", "object"]);

export const normalizeKey = (s: string) => [...s.toLowerCase()].filter((c) => isWordChar(c) && c !== "_" && c !== "$").join("");

/** The setting names a schema or example block touches: its words, less generic schema words and prose. Undefined when none is left. */
export function mirrorKeys(tokens: readonly Token[]): string[] | undefined {
  const keys: string[] = [];

  for (const t of tokens) {
    if (t.kind === "delimiter") continue;

    const text = t.text.length > 1 && (t.text[0] === '"' || t.text[0] === "'") ? t.text.slice(1, -1) : t.text;

    if (text.includes(" ") || GENERIC.has(text.toLowerCase()) || !isNaN(Number(text)) || text === "") continue;

    keys.push(normalizeKey(text));
  }

  return keys.length ? keys : undefined;
}

const extOf = (path: string) => path.slice(path.lastIndexOf(".") + 1).toLowerCase();

const baseOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/** A schema or example file: it restates settings the code defines. */
export function isMirrorFile(path: string): boolean {
  const base = baseOf(path).toLowerCase();

  return [".schema.", ".example.", ".sample."].some((m) => base.includes(m));
}

const DOCS_EXT = new Set(["md", "mdx", "markdown", "rst", "adoc"]);

const INSTRUCTION_FILES = new Set(["claude.md", "agents.md", "skill.md", "gemini.md", "copilot-instructions.md"]);

const INSTRUCTION_DIRS = new Set(["skills", ".claude", ".agents", ".cursor", "prompt", "prompts", "commands", "agents", "rules"]);

/** Files that tell an agent what to do are behaviour, not documentation, so they never count as docs. */
export function isDocsFile(path: string): boolean {
  const base = baseOf(path).toLowerCase();

  if (!DOCS_EXT.has(extOf(path)) || INSTRUCTION_FILES.has(base) || base.endsWith(".instructions.md") || base.startsWith("claude.")) return false;

  return !path.split("/").slice(0, -1).some((d) => INSTRUCTION_DIRS.has(d.toLowerCase()));
}
