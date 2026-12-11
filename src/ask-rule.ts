import { closeSync, fstatSync, openSync, readSync } from "node:fs";
import { isJsonObject, parseJson, stringField, type JsonValue } from "./json";

/**
 * When a workspace agent needs the user, it asks through the AskUserQuestion tool, which shows as `waiting` in the sidebar. A turn that ends on a question in plain text gives no such signal, so the agent
 * hook blocks that Stop once and tells the agent to ask with the tool. The hook imports this, so it imports only `json.ts`.
 */

/** The tool a workspace agent asks the user with. */
export const ASK_TOOL = "AskUserQuestion";

/** Told to an agent whose turn ended on a question in plain text. */
export const ASK_TOOL_REASON =
  `Your last message asks the user a question, or waits for their go-ahead ("ready to ship once you approve", "let me know if you want me to"), in plain text. Ask it with the ${ASK_TOOL} tool instead, so the workspace shows it is waiting on the user: give the question and 2 to 4 options (put your recommendation first). Do not repeat the question in text. When the work is done and you would ask whether to ship it, mark it for the user's local review with the \`local_review_ready\` tool instead and end the turn. If you are not waiting on the user, end the turn again.`;

/** The content blocks of one transcript line when it is an assistant message, else undefined. */
function assistantBlocks(line: string): JsonValue[] | undefined {
  let raw: JsonValue;

  try {
    raw = parseJson(line);
  } catch {
    return undefined;
  }

  if (!isJsonObject(raw) || raw.type !== "assistant" || !isJsonObject(raw.message)) {
    return undefined;
  }

  const content = raw.message.content;

  return Array.isArray(content) ? content : undefined;
}

/** Whether a transcript line is a prompt the user typed, not a tool result that the transcript also files as a user line. */
function isUserPrompt(line: string): boolean {
  let raw: JsonValue;

  try {
    raw = parseJson(line);
  } catch {
    return false;
  }

  if (!isJsonObject(raw) || raw.type !== "user" || !isJsonObject(raw.message)) {
    return false;
  }

  const content = raw.message.content;

  return !Array.isArray(content) || !content.some((b) => isJsonObject(b) && b.type === "tool_result");
}

/**
 * The text of the turn's last assistant message, from a transcript's JSONL tail: undefined when the last assistant
 * block is a tool call (the agent asked through a tool, or is still working) or there is none.
 */
export function lastAssistantText(transcript: string): string | undefined {
  const lines = transcript.split("\n").filter((l) => l.trim());

  for (const line of lines.toReversed()) {
    // the turn starts at the user's prompt: text before it is an earlier turn's
    if (isUserPrompt(line)) {
      return undefined;
    }

    const blocks = assistantBlocks(line);

    if (!blocks) {
      continue;
    }

    const last = blocks.findLast((b) => isJsonObject(b) && (b.type === "text" || b.type === "tool_use"));

    if (!isJsonObject(last)) {
      continue;
    }

    return last.type === "text" ? stringField(last, "text") : undefined;
  }

  return undefined;
}

/** `text` without fenced code blocks and inline code, whose question marks are code, not questions. */
const withoutCode = (text: string): string => text.replace(/```[\s\S]*?(```|$)/g, "").replace(/`[^`\n]*`/g, "");

/** A line that ends in a question mark, allowing closing markdown, quotes and brackets after it. */
const QUESTION_END = /\?[*_)\]"'”’]*\s*$/;

/** The last paragraph of `text` outside code, or undefined when there is none. */
const lastParagraph = (text: string): string | undefined =>
  withoutCode(text)
    .split(/\n\s*\n/)
    .map((p) => p.trim())
    .filter(Boolean)
    .at(-1);

/** Whether `text`'s last paragraph puts a question to the reader: one of its lines ends in a question mark. */
export function endsWithQuestion(text: string): boolean {
  const last = lastParagraph(text);

  return last !== undefined && last.split("\n").some((l) => QUESTION_END.test(l.trim()));
}

/** Offers and stated waits that hand the next move to the user without a question mark. Each needs a decision or approval word: a bare "let me know" or "ready for review" is a sign-off. */
const GO_AHEAD: RegExp[] = [
  /\b(?:do you |would you )?(?:want|like) me to\b/i,
  /\b(?:i can|i could|i'll|i will|we can|we could)\b[^.]*\bif you(?:'d| would| do)? (?:like|want|prefer|wish)\b/i,
  /\bif you(?:'d| would| do)? (?:like|want|prefer|wish)\b[^.]*\b(?:i can|i could|i'll|i will|we can|we could)\b/i,
  /\blet me know (?:if you(?:'d| would)? (?:like|want|prefer|approve|are happy|'re happy|are ok|'re ok)|when|whether|which|what you think|how you(?:'d| would)? like)\b/i,
  /\bsay (?:the word|go|yes)\b/i,
  /\bready to (?:ship|merge|push|submit|open|go|proceed|raise)\b[^.]*\b(?:approv|confirm|go-ahead|sign-off)/i,
  /\bready for your (?:approval|go-ahead|sign-off)\b/i,
  /\b(?:awaiting|waiting (?:for|on)|pending) (?:your|the user'?s?)\b[^.]*\b(?:approval|go-ahead|confirmation|decision|ok|okay|word|say|input|answer|reply)\b/i,
  /\b(?:once|when|as soon as) you(?:'ve| have)? (?:approved?|confirm(?:ed)?|said|given|okay(?:ed)?|signed off|told me)\b/i,
  /\b(?:once|when|as soon as) you(?:'re| are) (?:ready|happy|good|ok|okay)\b/i,
  /\b(?:on|with|after|pending) your (?:go-ahead|approval|say-so|ok|okay|confirmation|word|signal)\b/i,
];

/** A finished or negated action ("merged with your approval", "no longer waiting for your approval") is not a wait. */
const NOT_WAITING = /\b(?:no longer|not (?:waiting|awaiting|pending)|no need to wait|(?:merged|pushed|shipped|opened|landed|released|deployed|approved)\b[^.]*\b(?:with|after|on|per) your)\b/i;

/** Whether `text`'s last paragraph offers or waits for the user's go-ahead without asking a question: it should be asked with the tool. */
export function awaitsGoAhead(text: string): boolean {
  const last = lastParagraph(text)?.replaceAll("’", "'");

  return last !== undefined && !NOT_WAITING.test(last) && GO_AHEAD.some((re) => re.test(last));
}

/** The last turn's message is near the end of the transcript, so a Stop reads only this much of it. */
export const ASK_TAIL_BYTES = 256 * 1024;

/** The newest `bytes` of `path` as whole lines. */
export function readTail(path: string, bytes: number = ASK_TAIL_BYTES): string {
  const fd = openSync(path, "r");

  try {
    const size = fstatSync(fd).size;
    const from = Math.max(0, size - bytes);
    const buf = Buffer.alloc(size - from);
    readSync(fd, buf, 0, buf.length, from);
    const text = buf.toString("utf8");

    return from > 0 ? text.slice(text.indexOf("\n") + 1) : text;
  } finally {
    closeSync(fd);
  }
}

/** Whether the turn in `transcript` (a JSONL tail) ended on a plain-text question or an offer waiting on the user's go-ahead. */
export const endedOnQuestion = (transcript: string): boolean => {
  const text = lastAssistantText(transcript);

  return text !== undefined && (endsWithQuestion(text) || awaitsGoAhead(text));
};
