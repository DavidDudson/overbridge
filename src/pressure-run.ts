import { availableParallelism } from "node:os";
import { classInfo, MAX_NICE } from "./check-priority";
import { historyStore, type ReclaimRecord } from "./history";
import { type MachineRaw, type MachineSample, readMachine, sampleOf } from "./machine-load";
import { type Machine, type PressureAction, type PressureNote, type PressurePlan, describeAction, machineLine, planPressure, pressureMessage } from "./pressure";
import { emptyPressureState, type PressureState, readPressureState, writePressureState } from "./pressure-state";
import { metaDir } from "./paths";
import { pidAlive, threadIds } from "./proc";
import type { UsageSnapshot } from "./proc-usage";
import { loadRootLayers, type ReclaimConfig } from "./project-config";
import { programOf } from "./reclaim";
import { typeInto } from "./send";
import { readTopCache } from "./top";
import { appendFileSync } from "node:fs";
import { join } from "node:path";

export interface PressureDeps {
  config: () => ReclaimConfig;
  raw: () => MachineRaw;
  /** A fresh usage sample; undefined when the process list cannot be read. */
  sample: () => UsageSnapshot | undefined;
  machine: () => Machine;
  /** A workspace's priority class rank (0 highest) and how many classes there are. */
  classes: () => { rank: (ws: string) => number; count: number };
  readState: () => PressureState;
  writeState: (s: PressureState) => void;
  kill: (pid: number, signal: NodeJS.Signals) => void;
  alive: (pid: number) => boolean;
  sleep: (ms: number) => Promise<void>;
  renice: (nice: number, pids: number[]) => void;
  /** Continue `pids` after `seconds` even if everything else is gone. */
  watchdog: (pids: number[], seconds: number) => void;
  record: (ws: string, r: ReclaimRecord) => void;
  tell: (ws: string, text: string) => boolean;
  log: (line: string) => void;
  now: () => number;
}

export interface PressureReport {
  plan: PressurePlan;
  sample: MachineSample;
  dryRun: boolean;
}

/** Pids in the order a stop freezes them: a check's wrapper, then parents before children, so nothing respawns. */
const stopOrder = (pids: readonly number[]): number[] => [...pids].reverse();

/** One pass over the machine; undefined when the loop is off or the process list cannot be read. */
export async function pressurePass(deps: PressureDeps, forceDry = false): Promise<PressureReport | undefined> {
  const reclaim = deps.config();
  const c = reclaim.machine;
  const dryRun = forceDry || c.dryRun;

  // a one-off dry run (the CLI flag) touches nothing, not even what is asleep or the loop's counters
  if (!forceDry && (!reclaim.enabled || !c.enabled || dryRun)) {
    // nothing stopped by an earlier setting stays stopped
    const before = deps.readState();

    for (const s of before.asleep) s.pids.forEach((pid) => deps.kill(pid, "SIGCONT"));

    if (!reclaim.enabled || !c.enabled) {
      deps.writeState(emptyPressureState());

      return undefined;
    }

    deps.writeState({ ...before, asleep: [], deprioritised: [] });
  }

  const state = deps.readState();
  const raw = deps.raw();
  const sample = sampleOf(raw, state.prev);
  // a sleeper whose processes all exited is no sleeper
  const live = { ...state, asleep: state.asleep.filter((s) => s.pids.some(deps.alive)) };
  const snapshot = deps.sample();

  if (!snapshot) {
    // the cap holds even when the process list cannot be read
    const expired = live.asleep.filter((s) => deps.now() - s.since >= c.sleepMaxSeconds * 1_000);
    expired.forEach((s) => s.pids.forEach((pid) => deps.kill(pid, "SIGCONT")));
    deps.writeState({ ...live, asleep: live.asleep.filter((s) => !expired.includes(s)), prev: raw });

    return undefined;
  }

  const classes = deps.classes();
  const machine = deps.machine();
  const plan = planPressure({ sample, state: live, groups: snapshot.groups, machine, classRank: classes.rank, classCount: classes.count, config: c, now: deps.now() });
  const note: PressureNote = { machine: machineLine(sample), reasons: plan.assessment.reasons, sleepMaxSeconds: c.sleepMaxSeconds };

  // a dry run records what it would do and keeps nothing asleep
  const kept: PressureState = { ...plan.state, prev: raw };

  if (dryRun) {
    kept.asleep = [];
    kept.deprioritised = [];
  }

  if (!forceDry) deps.writeState(kept);

  for (const action of plan.actions) {
    if (dryRun) {
      deps.log(`dry run: would ${describeAction(action)} (${note.machine}; ${note.reasons.join("; ")})`);
      continue;
    }

    await apply(deps, action, note, plan, sample, reclaim.graceSeconds);
  }

  return { plan, sample, dryRun };
}

async function apply(deps: PressureDeps, action: PressureAction, note: PressureNote, plan: PressurePlan, sample: MachineSample, grace: number): Promise<void> {
  const reason: ReclaimRecord["reason"] = plan.assessment.cpuHot ? "cpu" : "memory";
  const base = { kind: "reclaim" as const, at: deps.now(), reason, cpuPercent: Math.round(sample.cpuPercent ?? 0), memPercent: Math.round(sample.memUsedPercent) };

  if (action.type === "resume") {
    action.sleeper.pids.forEach((pid) => deps.kill(pid, "SIGCONT"));
    deps.record(action.sleeper.ws, { ...base, procs: action.sleeper.pids.length, killed: [programOf(action.sleeper.label) ?? "unknown"], told: false, action: "resume", command: action.sleeper.label, sleptMs: deps.now() - action.sleeper.since });
    deps.log(`resumed ${action.sleeper.ws}: ${action.sleeper.label.slice(0, 80)} (${action.why})`);

    return;
  }

  const v = action.victim;
  const record = (told: boolean) => deps.record(v.ws, { ...base, procs: v.pids.length, killed: [programOf(v.label) ?? "unknown"], told, action: action.type, command: v.label });

  if (action.type === "deprioritise") {
    deps.renice(MAX_NICE, v.pids);
    record(false);
    deps.log(`deprioritised ${v.ws}: ${v.label.slice(0, 80)} (${note.machine})`);

    return;
  }

  if (action.type === "sleep") {
    deps.watchdog(v.stopPids, note.sleepMaxSeconds + 30);
    stopOrder(v.stopPids).forEach((pid) => deps.kill(pid, "SIGSTOP"));
    record(deps.tell(v.ws, pressureMessage(action, note)));
    deps.log(`stopped ${v.ws}: ${v.label.slice(0, 80)} (${note.machine})`);

    return;
  }

  // a stopped tree has to run to see the TERM, and a stopped check wrapper has to run to see its child die
  v.stopPids.forEach((pid) => deps.kill(pid, "SIGCONT"));
  v.pids.forEach((pid) => deps.kill(pid, "SIGTERM"));
  await deps.sleep(grace * 1_000);
  v.pids.filter(deps.alive).forEach((pid) => deps.kill(pid, "SIGKILL"));
  record(deps.tell(v.ws, pressureMessage(action, note)));
  deps.log(`killed ${v.ws}: ${v.label.slice(0, 80)} (${note.machine})`);
}

export const pressureLogPath = () => join(metaDir(), "pressure.log");

export const defaultPressureDeps = (sample: () => UsageSnapshot | undefined): PressureDeps => ({
  config: () => loadRootLayers().reclaim,
  raw: () => readMachine(),
  sample,
  machine: () => ({ cores: availableParallelism(), memKb: readMachine().memTotalKb }),
  classes: () => {
    const classes = loadRootLayers().checkClasses;

    return { rank: (ws) => classInfo(classes, readTopCache(ws).priority ?? "").rank, count: classes.length };
  },
  readState: () => readPressureState(),
  writeState: (s) => writePressureState(s),
  kill: (pid, signal) => {
    try {
      process.kill(pid, signal);
    } catch {
      // already gone
    }
  },
  alive: pidAlive,
  sleep: (ms) => Bun.sleep(ms),
  renice: (nice, pids) => {
    Bun.spawnSync({ cmd: ["renice", String(nice), "-p", ...pids.flatMap(threadIds).map(String)], stdin: "ignore", stdout: "ignore", stderr: "ignore" });
  },
  watchdog: (pids, seconds) => {
    Bun.spawn({ cmd: ["sh", "-c", 'sleep "$1"; shift; kill -CONT "$@" 2>/dev/null', "sh", String(seconds), ...pids.map(String)], stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
  },
  record: (ws, record) => {
    try {
      historyStore().append(ws, record);
    } catch {
      // history is best effort
    }
  },
  tell: (ws, text) => {
    try {
      typeInto(ws, text);

      return true;
    } catch {
      return false;
    }
  },
  log: (line) => {
    try {
      appendFileSync(pressureLogPath(), `${new Date().toISOString()} ${line}\n`);
    } catch {
      // the log is best effort
    }
  },
  now: Date.now,
});

