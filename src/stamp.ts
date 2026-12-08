/**
 * Throttle stamps are wall-clock times kept in files. A clock that stepped back, or a process with a skewed clock, leaves a stamp
 * in the future, and "now - at >= interval" then stays false until the clock catches up. These two read a stamp more than one
 * interval ahead of now as expired, so a throttle always recovers within one interval of its own clock.
 */

/** Whether a throttle stamped at `at` may run again at `now`: never stamped, an interval ago, or stamped further ahead than an interval. */
export const isDue = (at: number | undefined, now: number, intervalMs: number): boolean =>
  at === undefined || !Number.isFinite(at) || now - at >= intervalMs || at - now > intervalMs;

/** Whether a value read at `at` is past `maxAgeMs` at `now` (older, or stamped further ahead than that). */
export const isOlder = (at: number, now: number, maxAgeMs: number): boolean => now - at > maxAgeMs || at - now > maxAgeMs;

/** Whether a value read at `at` is still fresh at `now` for `maxAgeMs`: a stamp ahead of now by more than the age is not trusted. */
export const isYoung = (at: number | undefined, now: number, maxAgeMs: number): boolean => !isDue(at, now, maxAgeMs);
