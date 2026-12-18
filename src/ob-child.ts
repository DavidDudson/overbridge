import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { spawnCwd } from "./util";

/** The `ob` binary: `OVERBRIDGE_OB`, else `ob` on PATH. Throws when neither exists. */
export function obBinary(what: string): string {
  const ob = process.env.OVERBRIDGE_OB || Bun.which("ob");

  if (!ob) throw new Error(`${what}: the ob binary is not installed (set OVERBRIDGE_OB or put ob on PATH)`);

  return ob;
}

/** Run `ob <args>` in a detached child, so its scans and signals never hold up the caller. The TS CLI has no such command, so `selfCommand()` (which may be the TS entry) is not used. Resolves to its exit code; a missing `ob` rejects. */
export async function startObCommand(args: readonly string[]): Promise<number> {
  const proc = Bun.spawn({ cmd: [obBinary(`overbridge ${args.join(" ")}`), ...args], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("pass"));
}
