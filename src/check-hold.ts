import { type Clock, realClock, type Ticket, type TicketHold } from "./check-tickets";
import { isNumber, isRecord, isString } from "./util";

export const HOLD_ENV = "OVERBRIDGE_CHECK_HOLD";

export interface CheckHold extends TicketHold {
  queuedAtMs: number;
}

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

const holdsFor = (t: Ticket, who: Pick<Ticket, "ws" | "repo" | "command">, stamp: string, passDir: string): boolean =>
  t.hold !== undefined && t.ws === who.ws && t.repo === who.repo && t.command === who.command && t.hold.stamp === stamp && t.hold.passDir === passDir;

export const holderFor = (live: readonly Ticket[], who: Pick<Ticket, "ws" | "repo" | "command">, stamp: string, passDir: string): Ticket | undefined =>
  live.find((t) => holdsFor(t, who, stamp, passDir));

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
  timeoutSeconds?: number;
  fresh: boolean;
  force: boolean;
  hold: CheckHold;
}

export const holderArgv = (self: readonly string[], l: HolderLaunch): string[] => [
  ...self,
  "check",
  l.repo,
  "--ws",
  l.ws,
  ...(l.timeoutSeconds === undefined ? [] : ["--timeout-seconds", String(l.timeoutSeconds)]),
  ...(l.fresh ? ["--fresh"] : []),
  ...(l.force ? ["--force"] : []),
  "--",
  ...l.cmd,
];

export function holderEnv<Env extends Readonly<Record<string, string | undefined>>>(env: Env, hold: CheckHold) {
  const { CLAUDECODE: _agent, ...rest } = env;

  return { ...rest, [HOLD_ENV]: JSON.stringify(hold) };
}

