import { startObCommand } from "./ob-child";

/** How often the server runs a pass (the same beat as the priority pass). */
export const RECLAIM_PASS_MS = 20_000;

/** Run a pass in a detached child (`overbridge reclaim apply`, served by `ob`). Resolves to its exit code. */
export const startReclaimPass = (): Promise<number> => startObCommand(["reclaim", "apply"]);
