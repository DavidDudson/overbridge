import { appendFileSync } from "node:fs";

/**
 * Render stats for measuring: with `OVERBRIDGE_RENDER_STATS=<file>` set, every tmux spawn and every written frame of a
 * pane process appends one JSON line (who ran it, what, how long, how many bytes), never a command's arguments or a
 * frame's text. Unset, it costs one env read per call. `jq -s 'group_by(.who,.kind)'` folds the file per component.
 */

export const STATS_ENV = "OVERBRIDGE_RENDER_STATS";

/** The component a line belongs to: the CLI command the process runs (`sidebar`, `top`, `prs`), else `other`. */
export const whoAmI = (argv: string[] = process.argv): string => argv[2] ?? "other";

export type RenderRecord = { kind: "tmux"; sub: string; ms: number; ok: boolean } | { kind: "frame"; bytes: number; rows: number; totalRows: number; ok: boolean };

/** Append `record` when stats are on; never throws. */
export function recordRender(record: RenderRecord, env: Record<string, string | undefined> = process.env, now: () => number = Date.now): void {
  const file = env[STATS_ENV];

  if (!file) return;

  try {
    appendFileSync(file, `${JSON.stringify({ at: now(), who: whoAmI(), ...record })}\n`);
  } catch {
    // measuring must never break a pane
  }
}
