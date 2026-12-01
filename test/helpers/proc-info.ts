import type { ProcInfo } from "../../src/proc";

export const ROOT = "/r";

/** A process of root `ROOT`, idle and small; a test sets what it is about. */
export const procInfo = (o: Partial<ProcInfo> & { pid: number }): ProcInfo => ({
  ppid: 1,
  comm: "bun",
  command: "bun",
  cpuPercent: 0,
  cpuSeconds: 0,
  rssKb: 1024,
  elapsedSeconds: 60,
  env: { OVERBRIDGE_ROOT: ROOT },
  ...o,
});

/** A zellij server for `session`, run from `exe`. */
export const zellijServer = (pid: number, session: string, elapsedSeconds = 600, exe = "/opt/bin/zellij"): ProcInfo =>
  procInfo({ pid, comm: "zellij", command: `${exe} --server /tmp/zellij-1/contract_version_1/${session}`, elapsedSeconds, env: {} });

/** The tmux daemon overbridge starts for `session`. */
export const tmuxServer = (pid: number, session: string): ProcInfo =>
  procInfo({ pid, comm: "tmux", command: `tmux -f /r/.overbridge/tmux.conf start-server ; source-file /r/.overbridge/layout.tmux ; attach-session -t =${session}`, env: {} });

/** A pane process: `overbridge <sub> --ws <ws>`. */
export const pane = (pid: number, ppid: number, sub: string, ws: string): ProcInfo => procInfo({ pid, ppid, command: `bun /x/src/cli.ts ${sub} --ws ${ws}` });

/** A workspace agent: the supervisor and its `claude` child, which sets `OVERBRIDGE_NAME`. */
export const agent = (pid: number, ppid: number, ws: string): ProcInfo[] => [
  procInfo({ pid, ppid, command: `bun /x/src/cli.ts claude ${ws} -- --continue` }),
  procInfo({ pid: pid + 1, ppid: pid, comm: "claude", command: `claude --settings s.json --name ${ws}`, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: ws } }),
];
