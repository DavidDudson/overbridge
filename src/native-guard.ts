/**
 * What the guards do about `overbridge` called through Bash: find the invocations in a command, and read whether this
 * session's tool server is running. Both guards (workspace and orchestrator) use it; it runs on every Bash call.
 */
import { existsSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { commandInvocations } from "./check-scope";
import { isJsonNumber, isJsonObject, parseJson } from "./json";
import { nativeVerdict, type NativePolicy, type NativeVerdict } from "./native-tools";
import { metaDir } from "./paths";

/** The file the tool server of session `key` (a workspace name, or an orchestration tab) writes while it runs. */
export const mcpMarkerPath = (key: string) => join(metaDir(), "agent", key + ".mcp");

/** Record that this session's tool server (process `pid`) is up. */
export function writeMcpMarker(key: string, pid: number): void {
  const file = mcpMarkerPath(key);

  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, JSON.stringify({ pid }) + "\n");
}

/** Remove the marker if it is still this process's. */
export function clearMcpMarker(key: string, pid: number): void {
  if (readMarkerPid(key) === pid) unlinkSync(mcpMarkerPath(key));
}

function readMarkerPid(key: string): number | undefined {
  const file = mcpMarkerPath(key);

  if (!existsSync(file)) return undefined;

  try {
    const v = parseJson(readFileSync(file, "utf8"));

    return isJsonObject(v) && isJsonNumber(v.pid) ? v.pid : undefined;
  } catch {
    return undefined;
  }
}

/** Whether the session `key` has a tool server running: its marker names a live process. */
export function mcpLoaded(key: string): boolean {
  const pid = readMarkerPid(key);

  if (pid === undefined) return false;

  try {
    process.kill(pid, 0);

    return true;
  } catch {
    return false;
  }
}

/** The words after `overbridge` (or its `ws` alias) of each such invocation in the shell command `cmd`. */
export const overbridgeCalls = (cmd: string): string[][] => commandInvocations(cmd).filter((inv) => inv.program === "overbridge" || inv.program === "ws").map((inv) => inv.args);

/** The verdict for a Bash command under `policy`. */
export const nativeVerdictFor = (cmd: string, policy: NativePolicy): NativeVerdict => nativeVerdict(overbridgeCalls(cmd), policy);
