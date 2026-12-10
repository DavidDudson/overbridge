import { BASH_TOOL_TIMEOUT_SECONDS, type Clock, readTickets, realClock, splitLive, type Ticket, type TicketHold } from "./check-queue";
import { selfCommand } from "./paths";
import { isNumber, isRecord, isString } from "./util";

export const HOLD_ENV = "OVERBRIDGE_CHECK_HOLD";

export interface CheckHold extends TicketHold {
  queuedAtMs: number;
}

export const JOIN_MARGIN_SECONDS = 30;

export function parseHold(raw: string | undefined): CheckHold | undefined {
  if (!raw) {
    return undefined;
  }

  try {
    const v: unknown = JSON.parse(raw);

    return isRecord(v) && isNumber(v.queuedAtMs) && Number.isFinite(v.queuedAtMs) && isString(v.stamp) && isString(v.passDir) ? { queuedAtMs: v.queuedAtMs, stamp: v.stamp, passDir: v.passDir } : undefined;
  } catch {
    return undefined;
  }
}

export const holdsFor = (t: Ticket, who: Pick<Ticket, "ws" | "repo" | "command">, stamp: string, passDir: string): boolean =>
  t.hold !== undefined && t.ws === who.ws && t.repo === who.repo && t.command === who.command && t.hold.stamp === stamp && t.hold.passDir === passDir;

export const holderFor = (live: readonly Ticket[], who: Pick<Ticket, "ws" | "repo" | "command">, stamp: string, passDir: string): Ticket | undefined =>
  live.find((t) => holdsFor(t, who, stamp, passDir));

export const liveHolder = (who: Pick<Ticket, "ws" | "repo" | "command">, stamp: string, passDir: string, dir?: string): Ticket | undefined =>
  holderFor(splitLive(readTickets(dir)).live, who, stamp, passDir);

export const joinSeconds = (agent: boolean, waitSeconds: number, timeoutSeconds: number): number =>
  agent ? BASH_TOOL_TIMEOUT_SECONDS - JOIN_MARGIN_SECONDS : waitSeconds + timeoutSeconds;

export async function awaitHolder(holder: Pick<Ticket, "pid">, untilMs: number, alive: (pid: number) => boolean, clock: Clock = realClock): Promise<boolean> {
  while (alive(holder.pid)) {
    if (clock.now() >= untilMs) {
      return false;
    }

    await clock.sleep(Math.min(1_000, Math.max(0, untilMs - clock.now())));
  }

  return true;
}

export interface HolderLaunch {
  repo: string;
  ws: string;
  cmd: readonly string[];
  cwd: string;
  timeoutSeconds: number;
  fresh: boolean;
  hold: CheckHold;
}

export function spawnHolder(l: HolderLaunch): void {
  Bun.spawn({ cmd: holderArgv(l), cwd: l.cwd, env: holderEnv(process.env, l.hold), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
}

export const holderArgv = (l: HolderLaunch): string[] => [
  ...selfCommand(),
  "check",
  l.repo,
  "--ws",
  l.ws,
  "--timeout-seconds",
  String(l.timeoutSeconds),
  ...(l.fresh ? ["--fresh"] : []),
  "--",
  ...l.cmd,
];

export function holderEnv<Env extends Readonly<Record<string, string | undefined>>>(env: Env, hold: CheckHold) {
  const { CLAUDECODE: _agent, ...rest } = env;

  return { ...rest, [HOLD_ENV]: JSON.stringify(hold) };
}

export const detachedMessage = (command: string): string =>
  `overbridge check: this check keeps its place in the queue and runs detached once its turn comes; run the same command again, with no file changed, to get its result (it waits for the run, or replays it once done): ${command}`;
