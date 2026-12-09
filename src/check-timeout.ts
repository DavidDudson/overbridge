import type { Estimate } from "./check-estimate";

/** Where a run's time limit came from, shown in the "time limit" line `overbridge check` prints. */
export const TimeoutSource = { Default: "default", Heavy: "heavy", Rule: "rule", Adaptive: "adaptive" } as const;

export type TimeoutSource = (typeof TimeoutSource)[keyof typeof TimeoutSource];

/** `check-queue.timeout-rules` entry: a command that contains `match` gets `seconds`. */
export interface TimeoutRule {
  match: string;
  seconds: number;
}

/** The settings the limit is derived from; all root-config only, so a branch can't give itself longer. */
export interface TimeoutSettings {
  timeoutSeconds: number;
  heavyTimeoutSeconds: number;
  timeoutRules: readonly TimeoutRule[];
  /** A command's limit is at least this many times its usual passing run time; 0 turns it off. */
  timeoutHeadroom: number;
  /** The most the heavy and adaptive limits may reach; a rule is not capped. */
  maxTimeoutSeconds: number;
}

export interface TimeoutLimit {
  seconds: number;
  source: TimeoutSource;
}

/**
 * The time limit of one run. A `timeout-rules` entry wins (first match). Otherwise the base is `timeout-seconds`, or
 * `heavy-timeout-seconds` for a heavy command when that is longer. A command that has passed before then gets at least
 * `timeout-headroom` times its usual run time, up to `max-timeout-seconds`, so a necessary slow build is not killed
 * for being slow while a hang is still caught by the limit and the CPU stall check.
 */
export function timeoutFor(s: TimeoutSettings, command: string, heavy: boolean, estimate?: Pick<Estimate, "runMs">): TimeoutLimit {
  const rule = s.timeoutRules.find((r) => command.includes(r.match));

  if (rule) {
    return { seconds: rule.seconds, source: TimeoutSource.Rule };
  }

  const useHeavy = heavy && s.heavyTimeoutSeconds > s.timeoutSeconds;
  const base: TimeoutLimit = useHeavy ? { seconds: s.heavyTimeoutSeconds, source: TimeoutSource.Heavy } : { seconds: s.timeoutSeconds, source: TimeoutSource.Default };

  if (s.timeoutHeadroom > 0 && estimate) {
    const want = Math.ceil((s.timeoutHeadroom * estimate.runMs) / 1_000);
    const cap = Math.max(base.seconds, s.maxTimeoutSeconds);

    if (want > base.seconds) {
      return { seconds: Math.min(want, cap), source: TimeoutSource.Adaptive };
    }
  }

  return base;
}

/** What a rule for a command that keeps timing out would look like, with room over the slowest run seen. */
export const suggestedRule = (match: string, slowestSeconds: number): string => {
  const seconds = Math.max(30, Math.ceil((slowestSeconds * 1.5) / 30) * 30);

  return `check-queue: { timeout-rules: [{ match: ${JSON.stringify(match)}, seconds: ${seconds} }] }`;
};
