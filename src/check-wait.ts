export const CHECK_WAIT_REASON =
  "do not wait on a check: `overbridge check` waits briefly for its turn, then keeps its place in the queue and types its result into this session when it ends. Run it in the foreground (no run_in_background), and when it says it is queued, end your turn instead of sleeping, polling or reading its output";

export const CHECK_LOOP_REASON =
  "do not run `overbridge check` inside a for, while or until loop: each check waits for its own turn in a shared queue, so a loop holds a Bash call for the sum of the waits and a retry loop requeues a check that already gave up (exit 75). Queue each check as its own call and end your turn when it says it is queued";

export const LONG_SLEEP_SECONDS = 30;

export const LONG_SLEEP_REASON = `do not sleep ${LONG_SLEEP_SECONDS}s or more in a tool call: end your turn instead. overbridge types queued check results into this session, and its watch brings it back when CI fails, a conflict appears or a review bot comments`;

const UNIT_SECONDS = new Map([
  ["", 1],
  ["s", 1],
  ["m", 60],
  ["h", 3600],
  ["d", 86400],
]);

const SLEEP = /(?:^|[;&|(\n`]|\b(?:do|then|else|until|while|if))\s*(?:\S*\/)?sleep((?:\s+(?:'[\d.]+[smhd]?'|"[\d.]+[smhd]?"|[\d.]+[smhd]?))+)/g;

const CHECK = /(?:^|[;&|(\n`]|\b(?:do|then|else|until|while|if))\s*(?:\S*\/)?(?:overbridge|ws)\s+check\b/;

const LOOP = /(?:^|[;&|(\n`])\s*(?:for\s+\S+\s+in|while|until)\b(?=[\s\S]*\bdo\b)/;

const TASK_OUTPUT = /\/tasks\/[\w.-]+\.output\b/;

const CHECK_QUEUE_PATH = /\.overbridge\/(?:check-queue|check-wake)\b/;

const sleepSeconds = (args: string): number =>
  args
    .trim()
    .split(/\s+/)
    .map((word) => word.replace(/^(['"])(.*)\1$/, "$2"))
    .reduce((sum, word) => {
      const m = /^([\d.]+)([smhd]?)$/.exec(word);

      return m ? sum + Number(m[1]) * (UNIT_SECONDS.get(m[2] ?? "") ?? 1) : sum;
    }, 0);

export const longestSleep = (view: string): number => Math.max(0, ...[...view.matchAll(SLEEP)].map((m) => sleepSeconds(m[1] ?? "")));

export const runsCheck = (view: string): boolean => CHECK.test(view);

export function checkWaitRefusal(view: string, background: boolean): string | undefined {
  const sleeps = [...view.matchAll(SLEEP)].length > 0;

  if (background && runsCheck(view)) {
    return CHECK_WAIT_REASON;
  }

  if (sleeps && (TASK_OUTPUT.test(view) || CHECK_QUEUE_PATH.test(view))) {
    return CHECK_WAIT_REASON;
  }

  if (sleeps && LOOP.test(view) && runsCheck(view)) {
    return CHECK_WAIT_REASON;
  }

  if (LOOP.test(view) && runsCheck(view)) {
    return CHECK_LOOP_REASON;
  }

  return longestSleep(view) >= LONG_SLEEP_SECONDS ? LONG_SLEEP_REASON : undefined;
}
