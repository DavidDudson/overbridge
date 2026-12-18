import { ancestry, type Launcher, workspaceAbove } from "./agent-supervisor";
import { readProc } from "./proc";
import { readState } from "./state";
import { liveLauncher } from "./agent-verify";

/** Who runs a command that refuses callers by workspace (`block`): the workspace whose tab it runs in, if any, whether an agent runs it, and whether stdin is a terminal. */
export interface Caller {
  ws?: string | undefined;
  agent: boolean;
  /** An agent's shell has no terminal, and unsetting env vars cannot give it one. */
  interactive: boolean;
}

/**
 * The caller's workspace comes from the supervisor above it in the process tree, else `OVERBRIDGE_NAME`; it is an
 * agent when it runs under a supervisor or Claude Code marks its tools' environment (`CLAUDECODE`).
 */
export function currentCaller(env: Record<string, string | undefined> = process.env): Caller {
  const launchers = Object.fromEntries(
    Object.keys(readState().workspaces).flatMap((ws): [string, Launcher][] => {
      const l = liveLauncher(ws);

      return l ? [[ws, l]] : [];
    }),
  );

  const above = workspaceAbove(ancestry(process.pid, (pid) => readProc(pid)?.ppid), launchers);

  return { ws: above ?? (env.OVERBRIDGE_NAME || undefined), agent: above !== undefined || env.CLAUDECODE === "1", interactive: process.stdin.isTTY === true };
}
