import { type CheckHold, holderArgv, holderEnv, holderFor, type HolderLaunch } from "./check-hold";
import { readTickets, splitLive, type Ticket } from "./check-queue";
import { selfCommand } from "./paths";

export const liveHolder = (who: Pick<Ticket, "ws" | "repo" | "command">, hold: Pick<CheckHold, "stamp" | "passDir">, dir?: string): Ticket | undefined =>
  holderFor(splitLive(readTickets(dir)).live, who, hold.stamp, hold.passDir);

export function spawnHolder(l: HolderLaunch): void {
  Bun.spawn({ cmd: holderArgv(selfCommand(), l), cwd: l.cwd, env: holderEnv(process.env, l.hold), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
}
