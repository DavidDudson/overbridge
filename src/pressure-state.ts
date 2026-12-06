import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { cachedRead } from "./gauge";
import type { MachineRaw, MachineSample, Psi } from "./machine-load";
import { metaDir } from "./paths";
import { isNumber, isRecord, isString, type Json } from "./util";

/**
 * The machine-pressure loop's state file, `<meta>/pressure.json`. Light: the sidebar, the priority pass and the server's exit read it,
 * so it imports no process code. What is asleep is kept here, so a pass in a new process (or the server on exit) can resume it.
 */

/** A workspace tree the loop stopped with SIGSTOP. */
export interface Sleeper {
  ws: string;
  /** Every pid stopped (a check's wrapper first). */
  pids: number[];
  label: string;
  /** Epoch ms it was stopped. */
  since: number;
}

/** A workspace the loop paused (iceboxed with reason `paused`); only these are thawed when the machine is calm. */
export interface Paused {
  ws: string;
  /** Epoch ms it was paused. */
  since: number;
  /** It was paused for being idle, not for a heavy tree: it is removed after `pause-die-seconds` and has no `sleep-max-seconds` cap. */
  idle?: boolean;
}

export interface PressureState {
  at: number;
  /** Passes in a row over a limit, and passes in a row calm. */
  hot: number;
  clear: number;
  /** The highest rung reached in this episode: 0 none, 1 deprioritised, 2 stopped, 3 killed. */
  level: number;
  /** Epoch ms of the last step up the ladder. */
  actedAt: number;
  /** Workspaces whose build trees were reniced in this episode, so each is niced once. */
  deprioritised: string[];
  asleep: Sleeper[];
  paused: Paused[];
  /** Workspaces a pause was refused for in this episode, so the ladder moves on to a stop instead of retrying them; cleared when calm. */
  pauseFailed: string[];
  /** The read the next sample's rates are measured against. */
  prev?: MachineRaw | undefined;
  last?: MachineSample | undefined;
  reasons: string[];
}

export const emptyPressureState = (): PressureState => ({ at: 0, hot: 0, clear: 0, level: 0, actedAt: 0, deprioritised: [], asleep: [], paused: [], pauseFailed: [], reasons: [] });

export const pressureStatePath = () => join(metaDir(), "pressure.json");

const strings = (v: Json | undefined): string[] => (Array.isArray(v) ? v.filter(isString) : []);

function parseSleeper(v: Json): Sleeper[] {
  if (!isRecord(v) || !isString(v.ws) || !Array.isArray(v.pids)) return [];

  return [{ ws: v.ws, pids: v.pids.filter((p): p is number => isNumber(p) && Number.isInteger(p) && p > 1), label: isString(v.label) ? v.label : "", since: num(v.since) }];
}

const isNum = (v: Json | undefined): v is number => isNumber(v) && Number.isFinite(v);
const num = (v: Json | undefined, d = 0) => (isNum(v) ? v : d);
const optNum = (v: Json | undefined): number | undefined => (isNum(v) ? v : undefined);

function parsePsi(v: Json | undefined): Psi | undefined {
  return isRecord(v) && isNum(v.cpu) && isNum(v.memory) && isNum(v.memoryFull) && isNum(v.io) ? { cpu: v.cpu, memory: v.memory, memoryFull: v.memoryFull, io: v.io } : undefined;
}

/** The last raw read; a malformed one is none, which only costs the next sample its rates. */
function parseRaw(v: Json | undefined): MachineRaw | undefined {
  if (!isRecord(v) || !isRecord(v.cpu) || !isNum(v.at) || !isNum(v.cpu.busy) || !isNum(v.cpu.total)) return undefined;

  if (!isNum(v.memTotalKb) || !isNum(v.memAvailKb) || !isNum(v.swapTotalKb) || !isNum(v.swapFreeKb)) return undefined;

  return { at: v.at, cpu: { busy: v.cpu.busy, total: v.cpu.total }, memTotalKb: v.memTotalKb, memAvailKb: v.memAvailKb, swapTotalKb: v.swapTotalKb, swapFreeKb: v.swapFreeKb, swapPages: optNum(v.swapPages), psi: parsePsi(v.psi) };
}

function parseSample(v: Json | undefined): MachineSample | undefined {
  if (!isRecord(v) || !isNum(v.at) || !isNum(v.memUsedPercent) || !isNum(v.memAvailKb) || !isNum(v.memTotalKb) || !isNum(v.swapUsedPercent)) return undefined;

  return { at: v.at, cpuPercent: optNum(v.cpuPercent), memUsedPercent: v.memUsedPercent, memAvailKb: v.memAvailKb, memTotalKb: v.memTotalKb, swapUsedPercent: v.swapUsedPercent, swapRate: optNum(v.swapRate), psi: parsePsi(v.psi) };
}

/** Parse the file; a missing or malformed one is an empty state, so nothing stays asleep because of a bad file. */
export function parsePressureState(raw: Json): PressureState {
  if (!isRecord(raw)) return emptyPressureState();

  return {
    at: num(raw.at),
    hot: num(raw.hot),
    clear: num(raw.clear),
    level: num(raw.level),
    actedAt: num(raw.actedAt),
    deprioritised: strings(raw.deprioritised),
    asleep: Array.isArray(raw.asleep) ? raw.asleep.flatMap(parseSleeper) : [],
    paused: Array.isArray(raw.paused) ? raw.paused.flatMap((v): Paused[] => (isRecord(v) && isString(v.ws) ? [{ ws: v.ws, since: num(v.since), ...(v.idle === true ? { idle: true } : {}) }] : [])) : [],
    pauseFailed: strings(raw.pauseFailed),
    prev: parseRaw(raw.prev),
    last: parseSample(raw.last),
    reasons: strings(raw.reasons),
  };
}

export function readPressureState(file = pressureStatePath()): PressureState {
  try {
    return parsePressureState(JSON.parse(readFileSync(file, "utf8")));
  } catch {
    return emptyPressureState();
  }
}

export function writePressureState(state: PressureState, file = pressureStatePath()): void {
  mkdirSync(dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(state));
  renameSync(tmp, file);
}

/** The workspaces with something asleep, read again only when the file changed, for a pane that asks on every poll. */
export const readAsleepCached = (file = pressureStatePath()): ReadonlySet<string> => cachedRead(file, (raw) => new Set(parsePressureState(raw).asleep.map((s) => s.ws))) ?? new Set();

/** SIGCONT every recorded sleeper and forget them: the server's exit, a disabled loop, `overbridge reclaim resume`. Returns the workspaces resumed. */
export function resumeAll(file = pressureStatePath(), kill: (pid: number, signal: NodeJS.Signals) => void = (pid, signal) => process.kill(pid, signal)): string[] {
  const state = readPressureState(file);

  for (const s of state.asleep) {
    for (const pid of s.pids) {
      try {
        kill(pid, "SIGCONT");
      } catch {
        // gone already
      }
    }
  }

  if (state.asleep.length || state.deprioritised.length) writePressureState({ ...state, asleep: [], deprioritised: [], level: 0, hot: 0, clear: 0 }, file);

  return state.asleep.map((s) => s.ws);
}
