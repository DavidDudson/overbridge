import { startObCommand } from "./ob-child";

/** Run a pass in a detached child (`overbridge reclaim apply`, served by `ob`). Resolves to its exit code. */
export const startReclaimPass = (): Promise<number> => startObCommand(["reclaim", "apply"]);
