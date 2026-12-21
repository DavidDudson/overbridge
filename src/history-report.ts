/** `1h05m`, `4m12s`, `3.4s`, `120ms`: the shortest honest form of a duration. */
export function duration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)}ms`;

  if (ms < 10_000) return `${(ms / 1000).toFixed(1)}s`;
  const s = Math.round(ms / 1000);

  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);

  if (m < 60) return `${m}m${String(s % 60).padStart(2, "0")}s`;

  return `${Math.floor(m / 60)}h${String(m % 60).padStart(2, "0")}m`;
}
