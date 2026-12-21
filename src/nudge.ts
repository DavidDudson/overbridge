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
