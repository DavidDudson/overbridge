// Imports node builtins and the version only, so the hook and guard may import it.
import type { RustMode } from "./project-config";
import { overbridgeVersion } from "./version";

/** The tools the Rust guard judges (path and tool rules); a Bash call is judged by a later layer. */
export const SHADOW_TOOLS: ReadonlySet<string> = new Set(["Read", "Glob", "Grep", "LS", "Write", "Edit", "MultiEdit", "NotebookEdit"]);

/** Whether this call is compared: `rust.hook` is `shadow`, the kill switch is off, it is Claude's call and a tool the Rust guard judges. */
export function shadowWanted(mode: RustMode, env: Record<string, string | undefined>, tool: string | undefined, claude: boolean): boolean {
  return mode === "shadow" && claude && !(env.OVERBRIDGE_NO_RUST && env.OVERBRIDGE_NO_RUST !== "0") && tool !== undefined && SHADOW_TOOLS.has(tool);
}

/** The argv of `ob guard-shadow` for the TypeScript answer `reason` (undefined: allowed). */
export function shadowArgv(ob: string, reason: string | undefined, version = overbridgeVersion()): string[] {
  return [ob, "guard-shadow", "--version", version, "--ts", reason === undefined ? "allow" : "block", ...(reason === undefined ? [] : ["--reason", reason])];
}

/** A shadow run that outlives this is killed: it takes about a millisecond. */
const SHADOW_TIMEOUT_MS = 5_000;

/** Starts the shadow run, detached, with the payload on its stdin. A binary that is missing or will not start costs nothing. */
export function spawnShadow(payload: string, reason: string | undefined, env: Record<string, string | undefined> = process.env): void {
  try {
    const proc = Bun.spawn({ cmd: shadowArgv(env.OVERBRIDGE_OB || "ob", reason), stdin: new Blob([payload]), stdout: "ignore", stderr: "ignore", env: { ...env }, timeout: SHADOW_TIMEOUT_MS });

    proc.unref();
  } catch {
    // the comparison is optional
  }
}
