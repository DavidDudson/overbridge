/** The CodeRabbit CLI as a mob-review reviewer: its name and config. The run itself is `review coderabbit` in `crates/ob-work`. */

/** The reviewer's name in the panel, its result file (`<name>.json`) and history (`ReviewerTally.name`, the stats `source`). */
export const CODERABBIT = "coderabbit-cli";

/** `review.coderabbit.enabled`: `auto` runs it when the CLI is installed and notes a skip when it is not; `true` fails the reviewer when it cannot run; `false` leaves it out. */
type CodeRabbitEnabled = boolean | "auto";

export interface CodeRabbitConfig {
  enabled: CodeRabbitEnabled;
  /** Extra arguments for `coderabbit review`, after the ones overbridge sets. */
  flags: string[];
  /** The longest the review may run; it is killed and reported as timed out. */
  timeoutSeconds: number;
  /** How long a started CodeRabbit check on a PR reads as pending before it counts as absent: CodeRabbit is advisory, so nothing waits on it longer. */
  pendingSeconds: number;
}

/** The local CLI is advisory: a panel does not wait past this for it, however long its own docs say a review can take. */
const DEFAULT_CODERABBIT_TIMEOUT_SECONDS = 300;

const DEFAULT_CODERABBIT_PENDING_SECONDS = 300;

export const DEFAULT_CODERABBIT: CodeRabbitConfig = { enabled: "auto", flags: [], timeoutSeconds: DEFAULT_CODERABBIT_TIMEOUT_SECONDS, pendingSeconds: DEFAULT_CODERABBIT_PENDING_SECONDS };
