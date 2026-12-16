import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { selfCommand } from "./paths";
import { spawnCwd } from "./util";

/** How often the server runs a pass. */
export const PRIORITY_PASS_MS = 20_000;

/** Run a pass in a detached child (`overbridge priority apply`, served by `ob`), so its `ps` and renice calls never hold up the caller. Resolves to its exit code; a failed spawn rejects. */
export async function startPriorityPass(): Promise<number> {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "priority", "apply"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("pass"));
}
