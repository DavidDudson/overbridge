import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, numberField, parseJson } from "./json";
import { metaDir } from "./paths";

/**
 * The protocol between `overbridge relaunch` and the `overbridge claude` supervisor: the launcher file under
 * `<meta>/agent` and the process-tree lookups.
 */

/** The running `overbridge claude` supervisor of a workspace and its agent's pid. */
interface Launcher {
  pid: number;
  child: number;
}

const launcherPath = (ws: string, meta = metaDir()) => join(meta, "agent", `${ws}.launcher.json`);

function readObject(file: string) {
  try {
    const raw = parseJson(readFileSync(file, "utf8"));

    return isJsonObject(raw) ? raw : undefined;
  } catch {
    return undefined;
  }
}

function readLauncher(ws: string): Launcher | undefined {
  const raw = readObject(launcherPath(ws));
  const pid = raw && numberField(raw, "pid");
  const child = raw && numberField(raw, "child");

  return pid !== undefined && child !== undefined ? { pid, child } : undefined;
}

/** `pid` and its ancestors, nearest first, stopping at pid 1, a loop, or after 64 steps. */
export function ancestry(pid: number, parentOf: (pid: number) => number | undefined): number[] {
  const walk = (p: number | undefined, seen: readonly number[]): number[] =>
    p === undefined || p <= 1 || seen.includes(p) || seen.length >= 64 ? [...seen] : walk(parentOf(p), [...seen, p]);

  return walk(pid, []);
}

/**
 * Stop `ws`'s agent when its tab is not enough: the supervisor first (so it does not restart the agent), then the
 * agent. A pane the multiplexer did not close, or a removal from a shell outside the session, would otherwise leave
 * Claude running in a folder that is gone. Returns the pids signalled.
 */
export function stopLauncherProcs(ws: string, alive: (pid: number) => boolean, kill: (pid: number) => void): number[] {
  const l = readLauncher(ws);

  if (!l) return [];
  const pids = [l.pid, l.child].filter(alive);

  for (const pid of pids) {
    try {
      kill(pid);
    } catch {
      // already gone
    }
  }

  return pids;
}
