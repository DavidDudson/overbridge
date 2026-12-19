/** The pure half of `just gui-bench`: what a run measured and whether the head build regressed against the base build. */

/** The time to the first frame in ms, from the line `ob-gui` prints on stderr when `OB_GUI_BENCH` is set. */
export function parseFirstFrame(stderr: string): number | undefined {
  const match = /^first_frame_ms=(\d+(?:\.\d+)?)$/m.exec(stderr);

  return match?.[1] === undefined ? undefined : Number(match[1]);
}

/** What a window held open for `OB_GUI_IDLE_SECONDS` prints at its end: renders during the hold and its 95th percentile frame build time. */
export function parseRenderStats(stderr: string): { idleRenders: number; buildP95Us: number } | undefined {
  const idle = /^idle_renders=(\d+)$/m.exec(stderr)?.[1];
  const p95 = /^build_p95_us=(\d+)$/m.exec(stderr)?.[1];

  return idle === undefined || p95 === undefined ? undefined : { idleRenders: Number(idle), buildP95Us: Number(p95) };
}

/** A count held to a ceiling that needs no base build: it regresses when the head's value is above it. */
export function withinCeiling(name: string, head: number, ceiling: number): Verdict {
  return { name, base: ceiling, head, noise: 0, allowed: 0, regressed: head > ceiling };
}

/** The `p`th percentile (0 to 100) by linear interpolation; 0 for no values. */
export function percentile(values: readonly number[], p: number): number {
  const sorted = [...values].sort((x, y) => x - y);
  const last = sorted.length - 1;

  if (last < 0) return 0;
  const rank = (p / 100) * last;
  const low = Math.floor(rank);
  const high = Math.ceil(rank);
  const lowValue = sorted[low] ?? 0;
  const highValue = sorted[high] ?? lowValue;

  return lowValue + (highValue - lowValue) * (rank - low);
}

/** A metric's budget: the head may exceed the base by this share of the base, and by no less than `floor` (the unit's own noise). */
export type Allowance = { relative: number; floor: number };

export type Verdict = { name: string; base: number; head: number; noise: number; allowed: number; regressed: boolean };

/**
 * Compares the middle of the base runs with the middle of the head runs. The head may be worse by the largest of
 * the relative allowance, the unit floor and the spread of the base runs themselves (their interquartile range), so
 * a noisy machine widens the gate instead of failing it.
 */
export function compare(name: string, base: readonly number[], head: readonly number[], allowance: Allowance): Verdict {
  const baseMid = percentile(base, 50);
  const headMid = percentile(head, 50);
  const noise = percentile(base, 75) - percentile(base, 25);
  const allowed = Math.max(allowance.relative * baseMid, allowance.floor, noise);

  return { name, base: baseMid, head: headMid, noise, allowed, regressed: headMid - baseMid > allowed };
}

/** Runs of the two arms in alternating order, `first` leading, so drift in the machine's load hits both alike. */
export function alternate<T>(runs: number, first: T, second: T): T[] {
  return Array.from({ length: runs * 2 }, (_, index) => (index % 2 === 0 ? first : second));
}

/** CPU use in percent of one core between two samples of `utime + stime` clock ticks taken `seconds` apart. */
export function cpuPercent(ticksBefore: number, ticksAfter: number, ticksPerSecond: number, seconds: number): number {
  return seconds <= 0 ? 0 : ((ticksAfter - ticksBefore) / ticksPerSecond / seconds) * 100;
}

export function renderVerdicts(verdicts: Verdict[]): string {
  return verdicts
    .map((v) => `${v.regressed ? "FAIL" : "ok  "} ${v.name.padEnd(16)} base ${v.base.toFixed(1)}  head ${v.head.toFixed(1)}  allowed +${v.allowed.toFixed(1)} (noise ${v.noise.toFixed(1)})`)
    .join("\n");
}
