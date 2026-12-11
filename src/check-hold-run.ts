import { type CheckHold, holderArgv, holderEnv, holderFor, type HolderLaunch } from "./check-hold";
import { readTickets, splitLive, type Ticket } from "./check-queue";
import { selfCommand } from "./paths";

export const liveHolder = (who: Pick<Ticket, "ws" | "repo" | "command">, hold: Pick<CheckHold, "stamp" | "passDir">, dir?: string): Ticket | undefined =>
  holderFor(splitLive(readTickets(dir)).live, who, hold.stamp, hold.passDir);

export function spawnHolder(l: HolderLaunch): void {
  const cmd = holderArgv(selfCommand(), l);

  try {
    Bun.spawn({ cmd, cwd: l.cwd, env: holderEnv(process.env, l.hold), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
  } catch (e) {
    throw new Error(`could not start the detached check (${JSON.stringify(cmd.slice(0, 3))} in ${l.cwd}; execPath ${String(process.execPath)}, argv ${JSON.stringify(process.argv.slice(0, 2))}, SELF ${String(process.env.OVERBRIDGE_SELF)}/${String(process.env.WS_SELF)}): ${e instanceof Error ? e.message : String(e)}`, { cause: e });
  }
}
