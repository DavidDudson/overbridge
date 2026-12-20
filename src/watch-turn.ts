import { existsSync } from "node:fs";
import { join } from "node:path";

/** Every task the watch types carries this (`promptFor`); the hook marks a turn that starts with it. Claude only: agy's hook payload has no prompt. */
export const WATCH_MARKER = "overbridge watch:";

export const isWatchPrompt = (prompt: string | undefined): boolean => prompt !== undefined && prompt.includes(WATCH_MARKER);

const watchTurnPath = (meta: string, ws: string): string => join(meta, "agent", `${ws}.watch-turn`);

export const inWatchTurn = (meta: string, ws: string): boolean => existsSync(watchTurnPath(meta, ws));
