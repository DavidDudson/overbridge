import { fileStore, type HistoryStore } from "./history";
import { metaDir } from "./paths";
import { join } from "node:path";

/**
 * How long each overbridge hook process takes, so intermittent hook timeouts can be traced to a stage. A hook run builds a timer
 * at its start, wraps its stages in `run`/`wait`, and writes one `HookRecord` when it ends. The agent hook and the guard import
 * this on every tool call, so it imports `history.ts`, `paths.ts` and node builtins only, and a fault in it never reaches the agent.
 */

/** The hook timing files are small and old ones matter little: a quarter of the history file's size keeps weeks of calls. */
const HOOK_TIMING_MAX_BYTES = 1024 * 1024;

const hookTimingDir = () => join(metaDir(), "hook-timing");

/** The store the hook timing records go to. */
export const hookTimingStore = (): HistoryStore => fileStore(hookTimingDir(), HOOK_TIMING_MAX_BYTES);

