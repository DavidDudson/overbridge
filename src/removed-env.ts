/** Variables 2.0 stopped reading. A stale one with no `OVERBRIDGE_*` twin would be ignored silently, so the CLI refuses to start. */
const REMOVED = ["ROOT", "NAME", "SELF", "SESSION"] as const;

/** The startup error for a removed `WS_*` variable that is set while its `OVERBRIDGE_*` replacement is not. */
export function removedEnvError(env: Record<string, string | undefined>): string | undefined {
  for (const key of REMOVED) {
    if (env[`WS_${key}`] !== undefined && env[`OVERBRIDGE_${key}`] === undefined) return `overbridge: WS_${key} was removed in 2.0, use OVERBRIDGE_${key}`;
  }

  return undefined;
}
