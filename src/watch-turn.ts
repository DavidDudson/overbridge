import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** Every task the watch types carries this (`promptFor`); the hook marks a turn that starts with it. Claude only: agy's hook payload has no prompt. */
export const WATCH_MARKER = "overbridge watch:";

export const isWatchPrompt = (prompt: string | undefined): boolean => prompt !== undefined && prompt.includes(WATCH_MARKER);

export const watchTurnPath = (meta: string, ws: string): string => join(meta, "agent", `${ws}.watch-turn`);

/** On a `UserPromptSubmit`: set the marker when the watch sent `prompt`, clear it otherwise. */
export function recordWatchTurn(meta: string, ws: string, prompt: string | undefined): void {
  const path = watchTurnPath(meta, ws);

  if (isWatchPrompt(prompt)) {
    mkdirSync(join(meta, "agent"), { recursive: true });
    writeFileSync(path, "");
  } else {
    rmSync(path, { force: true });
  }
}

export const inWatchTurn = (meta: string, ws: string): boolean => existsSync(watchTurnPath(meta, ws));
