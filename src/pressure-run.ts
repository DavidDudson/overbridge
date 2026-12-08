import { LOCAL_CALL_TIMEOUT_MS } from "./bounded";
import { availableParallelism } from "node:os";
import { classInfo, MAX_NICE } from "./check-priority";
import { historyStore, type ReclaimRecord } from "./history";
import { type MachineRaw, type MachineSample, readMachine, sampleOf } from "./machine-load";
import { type Machine, type PressureAction, type PressureNote, type PressurePlan, describeAction, machineLine, planPressure, pressureMessage } from "./pressure";
import { emptyPressureState, type Paused, type PressureState, readPressureState, writePressureState } from "./pressure-state";
import { metaDir } from "./paths";
import { pidAlive, threadIds } from "./proc";
import type { UsageSnapshot } from "./proc-usage";
import { loadRootLayers, type ReclaimConfig } from "./project-config";
import { programOf } from "./reclaim";
import { typeInto } from "./send";
import { gitClean, readTopCache } from "./top";
import { everyClaimHasPr } from "./merge-sweep";
import { isAdmin } from "./admin";
import { AT_REST, readAgentState } from "./agent-state";
import { CleanupCause } from "./cleanup-log";
import { beginRemoval, Landing } from "./remove";
import { defaultMux } from "./mux";
import { icebox, thaw } from "./icebox";
import { isOrchestrationTab } from "./orchestration";
import { IceboxReason, iceboxReason, isIceboxed, isRemoving, readState } from "./state";
import { errorMessage } from "./util";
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
  /** Whether `ws` may be paused now: an agent workspace that is not iceboxed or going, with nothing unsaved. Unset: the loop never pauses. */
  pausable?: (ws: string) => boolean;
  /** Pause `ws` (stop its checks and apps, write a handoff saying `note`, close its tab, ice it as paused); resolves "" once paused, else the refusal. */
  pause?: (ws: string, note: string) => Promise<string>;
  /** Whether `ws`'s agent is at rest; such a workspace is paused first. */
  idle?: (ws: string) => boolean;
  /** Remove a paused idle `ws` that stayed paused too long; returns "" once under way, else the refusal. */
  remove?: (ws: string) => string;
  /** Thaw `ws` if it is still paused (a workspace thawed or frozen by hand since is left alone); returns "" when done, else why not. */
  unpause?: (ws: string) => string;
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

    for (const p of before.paused) deps.unpause?.(p.ws);

    if (!reclaim.enabled || !c.enabled) {
      deps.writeState(emptyPressureState());

      return undefined;
    }

    deps.writeState({ ...before, asleep: [], paused: [], deprioritised: [] });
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
  const plan = planPressure({ sample, state: live, groups: snapshot.groups, machine, classRank: classes.rank, classCount: classes.count, config: c, now: deps.now(), pausable: deps.pausable, idle: deps.idle });
  const note: PressureNote = { machine: machineLine(sample), reasons: plan.assessment.reasons, sleepMaxSeconds: c.sleepMaxSeconds };

  // a dry run records what it would do and keeps nothing asleep
  const kept: PressureState = { ...plan.state, prev: raw };

  if (dryRun) {
    kept.asleep = [];
    kept.paused = [];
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

  if (action.type === "unpause") {
    const failed = deps.unpause?.(action.paused.ws) ?? "";

    if (failed) {
      // the planner already forgot it: a failed thaw is put back so the next pass tries again
      track(deps, action.paused);
      deps.log(`could not unpause ${action.paused.ws}: ${failed}`);

      return;
    }

    deps.record(action.paused.ws, { ...base, procs: 0, killed: [], told: false, action: "unpause", command: "paused workspace", sleptMs: deps.now() - action.paused.since });
    deps.log(`unpaused ${action.paused.ws} (${action.why})`);

    return;
  }

  if (action.type === "remove") {
    const refusal = deps.remove?.(action.paused.ws) ?? "removing is not available";

    // a refused removal stays paused (and thaws on calm); its clock starts again
    if (refusal) track(deps, { ...action.paused, since: deps.now() });

    deps.record(action.paused.ws, { ...base, procs: 0, killed: [], told: false, action: "remove", command: "paused idle workspace", sleptMs: deps.now() - action.paused.since });
    deps.log(refusal ? `kept paused ${action.paused.ws}: ${refusal}` : `removing ${action.paused.ws}: idle and paused too long`);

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

  if (action.type === "pause") {
    const refusal = (await deps.pause?.(v.ws, pressureMessage(action, note))) ?? "pausing is not available";

    if (refusal !== "") {
      // not paused after all: forget it and skip it for this episode, so the next step (after the cooldown) climbs to a stop
      const now = deps.readState();
      deps.writeState({ ...now, paused: now.paused.filter((p) => p.ws !== v.ws), pauseFailed: [...new Set([...now.pauseFailed, v.ws])] });
      deps.log(`could not pause ${v.ws}: ${refusal}`);

      return;
    }

    record(false);
    deps.log(`paused ${v.ws}: ${v.label.slice(0, 80)} (${note.machine})`);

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

/** Put `entry` back in the paused list (its thaw or removal failed), so a later pass retries it. */
function track(deps: PressureDeps, entry: Paused): void {
  const now = deps.readState();

  if (!now.paused.some((p) => p.ws === entry.ws)) deps.writeState({ ...now, paused: [...now.paused, entry] });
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
    Bun.spawnSync({ cmd: ["renice", String(nice), "-p", ...pids.flatMap(threadIds).map(String)], stdin: "ignore", stdout: "ignore", stderr: "ignore", timeout: LOCAL_CALL_TIMEOUT_MS });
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
  pausable: (ws) => {
    const w = readState().workspaces[ws];

    return w !== undefined && !isOrchestrationTab(ws) && !w.review && !isAdmin(w) && !isIceboxed(w) && !isRemoving(w) && gitClean(ws);
  },
  pause: async (ws, note) => {
    try {
      // icebox closes the tab only from inside the session; without it the agent would keep running under a paused mark
      if (!defaultMux().inSession()) return "no multiplexer session to close the tab in";

      await icebox(ws, { reason: IceboxReason.Paused, next: note });

      return "";
    } catch (e) {
      // icebox marks the workspace before it closes the tab: one that is marked is paused, whatever failed after
      const marked = readState().workspaces[ws]?.iceboxed;

      return marked && iceboxReason(marked) === IceboxReason.Paused ? "" : errorMessage(e);
    }
  },
  idle: (ws) => {
    const s = readAgentState(ws);

    return s !== undefined && AT_REST.has(s);
  },
  remove: (ws) => {
    const i = readState().workspaces[ws]?.iceboxed;

    if (!i || iceboxReason(i) !== IceboxReason.Paused) return "";

    const w = readState().workspaces[ws];

    // removal is one-way: only a workspace whose branches all have a PR (so the watch can recreate it) and that holds nothing unsaved or stashed
    if (!w || !everyClaimHasPr(w)) return "a claimed branch has no PR";

    if (!gitClean(ws)) return "holds unsaved work";

    return beginRemoval(ws, { landing: Landing.IfFocused, cause: CleanupCause.Paused }) ?? "";
  },
  unpause: (ws) => {
    const i = readState().workspaces[ws]?.iceboxed;

    if (!i || iceboxReason(i) !== IceboxReason.Paused) return "";

    try {
      thaw(ws, { prompt: "The machine is calm again: you were paused because it was overloaded. Carry on, but push and use overbridge pr-checks rather than starting heavy local work at once." });

      return "";
    } catch (e) {
      return errorMessage(e);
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

