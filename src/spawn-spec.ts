/** What starts a workspace's agent in a terminal the GUI hosts (`GET /ws/<ws>/spawn/agent`, schema `gui-spawn`). */
export interface SpawnSpec {
  argv: string[];
  env: Record<string, string>;
  cwd: string;
}

/** The invocation `claude()` runs under tmux, as the spec: one launch, two hosts. */
export const spawnSpecOf = (inv: { cmd: string[]; cwd: string; env: Record<string, string> }): SpawnSpec => ({ argv: [...inv.cmd], env: { ...inv.env }, cwd: inv.cwd });
