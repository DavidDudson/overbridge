import type { PrChecksTarget } from "./pr-checks";
import { failureOf } from "./pr-status";
import type { PrSyncResult } from "./pr-sync";

/** `overbridge pr sync [repo] [--rebase] [--continue] [--no-push]`: one JSON line. Exit 0 whenever it ran, as `pr status` does: a stop is data with the next command. */
export async function prSyncCommand(
  resolve: () => PrChecksTarget,
  o: { rebase: boolean; continue: boolean; noPush: boolean },
  repo: string | undefined,
  run?: (target: PrChecksTarget, o: { rebase: boolean; continue: boolean; noPush: boolean }) => Promise<PrSyncResult>,
  out: (line: string) => void = (line) => void process.stdout.write(line),
): Promise<number> {
  let result: object;

  try {
    const go = run ?? (await import("./pr-sync-run")).prSyncRun;

    result = await go(resolve(), o);
  } catch (e) {
    result = failureOf("target", e instanceof Error ? e.message : String(e), "overbridge pr sync " + (repo ?? "<repo>") + " --pr <number>");
  }

  out(JSON.stringify(result) + "\n");

  return 0;
}
