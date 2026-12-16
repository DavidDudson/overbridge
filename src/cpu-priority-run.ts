import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { spawnCwd } from "./util";

/** How often the server runs a pass. */
export const PRIORITY_PASS_MS = 20_000;

/** Run a pass in a detached child (`overbridge priority apply`, served by `ob`), so its `ps` and renice calls never hold up the caller. Resolves to its exit code; a failed spawn rejects. */
export async function startPriorityPass(): Promise<number> {
  // the TS CLI has no `priority` command: only `ob` serves it, so `selfCommand()` (which may be the TS entry) is not used
  const ob = process.env.OVERBRIDGE_OB || Bun.which("ob");

  if (!ob) throw new Error("overbridge priority apply: the ob binary is not installed (set OVERBRIDGE_OB or put ob on PATH)");

  const proc = Bun.spawn({ cmd: [ob, "priority", "apply"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("pass"));
}
