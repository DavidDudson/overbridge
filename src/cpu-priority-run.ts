import { startObCommand } from "./ob-child";

/** How often the server runs a pass. */
export const PRIORITY_PASS_MS = 20_000;

/** Run a pass in a detached child (`overbridge priority apply`, served by `ob`). Resolves to its exit code. */
export const startPriorityPass = (): Promise<number> => startObCommand(["priority", "apply"]);
