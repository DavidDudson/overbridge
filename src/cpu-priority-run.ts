import { startObCommand } from "./ob-child";

/** Run a pass in a detached child (`overbridge priority apply`, served by `ob`). Resolves to its exit code. */
export const startPriorityPass = (): Promise<number> => startObCommand(["priority", "apply"]);
