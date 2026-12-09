/**
 * Human involvement: how often a person sent the agent a message, how long those messages were, and how many
 * questions and permission prompts the agent put to them. Pure and import-free: `history.ts` folds records into it and
 * the hook-light history path may import it. It holds counts and lengths only, never the text (`human-input.ts` keeps that).
 */

/** Upper bounds, in characters, of the length buckets; one more bucket holds everything longer. */
export const HUMAN_BUCKET_LIMITS: readonly number[] = [20, 100, 500, 2000];

/** Labels of the length buckets, in order. */
export const HUMAN_BUCKET_LABELS: readonly string[] = ["≤20", "≤100", "≤500", "≤2000", ">2000"];

export interface HumanStats {
  /** Prompts a person sent (`UserPromptSubmit`), apart from the ones the watch typed. */
  prompts: number;
  /** Prompts the watch or another automation typed: not human involvement. */
  auto: number;
  /** Human prompts whose length was recorded (records from before it was kept have none). */
  measured: number;
  /** Characters over the measured prompts, and the longest. */
  chars: number;
  maxChars: number;
  /** Measured prompts per length bucket (`HUMAN_BUCKET_LABELS`). */
  buckets: number[];
  /** Questions and plan approvals put to the user (`AskUserQuestion`, `ExitPlanMode`); answered when the call finished, declined when it failed. */
  questionsAsked: number;
  questionsAnswered: number;
  questionsDeclined: number;
  /** Permission and elicitation prompts; answered when the tool then ran, declined when it failed. */
  permissionsAsked: number;
  permissionsAnswered: number;
  permissionsDeclined: number;
}

export const emptyHuman = (): HumanStats => ({
  prompts: 0, auto: 0, measured: 0, chars: 0, maxChars: 0, buckets: HUMAN_BUCKET_LABELS.map(() => 0),
  questionsAsked: 0, questionsAnswered: 0, questionsDeclined: 0, permissionsAsked: 0, permissionsAnswered: 0, permissionsDeclined: 0,
});

/** The bucket a prompt of `chars` characters falls in. */
export function bucketOf(chars: number): number {
  const at = HUMAN_BUCKET_LIMITS.findIndex((limit) => chars <= limit);

  return at < 0 ? HUMAN_BUCKET_LIMITS.length : at;
}

/** Count one prompt into `h`. `chars` is undefined for a record from before lengths were kept. */
export function addPrompt(h: HumanStats, chars: number | undefined, auto: boolean): void {
  if (auto) {
    h.auto++;

    return;
  }

  h.prompts++;

  if (chars === undefined) return;
  h.measured++;
  h.chars += chars;
  h.maxChars = Math.max(h.maxChars, chars);
  h.buckets[bucketOf(chars)]!++;
}

/** Add `from` into `into`; a summary from before this was kept has none. */
export function addHuman(into: HumanStats, from: HumanStats | undefined): void {
  if (!from) return;
  into.prompts += from.prompts;
  into.auto += from.auto;
  into.measured += from.measured;
  into.chars += from.chars;
  into.maxChars = Math.max(into.maxChars, from.maxChars);

  for (const [i, n] of from.buckets.entries()) into.buckets[i] = (into.buckets[i] ?? 0) + n;
  into.questionsAsked += from.questionsAsked;
  into.questionsAnswered += from.questionsAnswered;
  into.questionsDeclined += from.questionsDeclined;
  into.permissionsAsked += from.permissionsAsked;
  into.permissionsAnswered += from.permissionsAnswered;
  into.permissionsDeclined += from.permissionsDeclined;
}

/** Mean characters per measured prompt. */
export const meanChars = (h: HumanStats): number => (h.measured > 0 ? h.chars / h.measured : 0);

/** A prompt or question was asked of a person and went unanswered: asked minus answered minus declined. */
export const unanswered = (asked: number, answered: number, declined: number): number => Math.max(0, asked - answered - declined);

/** The involvement lines of a summary, or none when there was none. */
export function humanLines(h: HumanStats | undefined): string[] {
  if (!h || (h.prompts === 0 && h.questionsAsked === 0 && h.permissionsAsked === 0)) return [];

  const s = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

  const lines = [
    `human    ${s(h.prompts, "prompt")}${h.auto ? ` (+${h.auto} automated)` : ""}` +
      (h.measured ? `, ${h.chars} chars, mean ${Math.round(meanChars(h))}, longest ${h.maxChars}` : ""),
  ];

  if (h.measured) lines.push(`lengths  ${HUMAN_BUCKET_LABELS.map((l, i) => `${l} ${h.buckets[i] ?? 0}`).join("  ")}`);

  lines.push(
    `asked    questions ${h.questionsAsked} (${h.questionsAnswered} answered, ${h.questionsDeclined} declined)  permissions ${h.permissionsAsked} (${h.permissionsAnswered} allowed, ${h.permissionsDeclined} declined)`,
  );

  return lines;
}
