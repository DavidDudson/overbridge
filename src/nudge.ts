/** A check context as the batched read gives it. */
export interface CheckContext {
  name?: string;
  context?: string;
  status?: string;
  conclusion?: string;
  state?: string;
}

const FAILED_CONCLUSIONS = new Set(["FAILURE", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED"]);
const FAILED_STATES = new Set(["FAILURE", "ERROR"]);

/** Most failing checks a message or row names. */
const MAX_FAILING = 10;

/** The sorted names of the failed checks in `contexts`: a completed check run that failed, or a commit status in error. */
export function failingChecks(contexts: readonly CheckContext[]): string[] {
  const names = contexts.flatMap((c) => {
    const failed = c.status !== undefined ? c.status === "COMPLETED" && FAILED_CONCLUSIONS.has(c.conclusion ?? "") : FAILED_STATES.has(c.state ?? "");
    const name = c.name ?? c.context;

    return failed && name && !/coderabbit/i.test(name) ? [name] : [];
  });

  return [...new Set(names)].toSorted().slice(0, MAX_FAILING);
}

/** What the watch remembers about the last nudge of one unit (a workspace's PR or stack). */
export interface NudgeRecord {
  hash: string;
  /** When it was last sent (ISO). */
  at: string;
  /** Times this same need-set was sent. */
  count: number;
  /** When the PR was flagged as stuck instead of nudged again (ISO). */
  flagged?: string;
  /** A failed delivery (ISO): retried after the cooldown. */
  failedAt?: string;
  /** The PRs (`owner/name#n`) the unit covers, so @prs can mark a flagged one. */
  prs?: string[];
}
