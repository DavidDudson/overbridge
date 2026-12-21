
/** Every task the watch types carries this (`promptFor`); the hook marks a turn that starts with it. Claude only: agy's hook payload has no prompt. */
const WATCH_MARKER = "overbridge watch:";

export const isWatchPrompt = (prompt: string | undefined): boolean => prompt !== undefined && prompt.includes(WATCH_MARKER);
