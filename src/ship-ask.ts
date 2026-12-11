import { isJsonObject, type JsonObject, type JsonValue, stringField } from "./json";

export const SHIP_ASK_REASON =
  "Do not ask whether to ship, push or open the PR: mark the work for the user's local review with the `local_review_ready` tool (`overbridge local-review ready --summary \"<one line>\"`) and end the turn. The sidebar lists it with your summary, and the user reviews it there. Ask with AskUserQuestion only about something else.";

const SHIP_WORDS = /\b(?:ship(?:ping)?\s+(?:it|this|that|them|the (?:pr|pull request|branch|work|change|changes|fix))\b|(?:open|raise|create|file|submit)\s+(?:a|the|this|that|your|my)?\s*(?:draft\s+)?(?:pr|pull request)\b|push(?:ing)?\s+(?:it|this|that|them|the (?:branch|work|changes|commits))\b|(?:ready|ok|okay|good) to (?:merge|push|ship)\b|\bship(?:\s+(?:now|today))?\s*\?)/i;

const texts = (q: JsonValue): string[] => {
  if (!isJsonObject(q)) {
    return [];
  }

  return [stringField(q, "question"), stringField(q, "header")].filter((t): t is string => t !== undefined);
};

export function asksToShip(input: JsonObject): boolean {
  const questions = Array.isArray(input.questions) ? input.questions : [];

  return questions.some((q) => texts(q).some((t) => SHIP_WORDS.test(t)));
}
