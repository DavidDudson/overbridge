import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { availableParallelism, totalmem } from "node:os";
import { dirname, join } from "node:path";
import { historyStore, type ReclaimRecord } from "./history";
import { isJsonObject, numberField, parseJson } from "./json";
import { metaDir, selfCommand } from "./paths";
import { pidAlive } from "./proc";
import { type Hog, type Machine, planReclaim, type ReclaimPlan, type ReclaimState, emptyReclaimState, programOf, reclaimMessage } from "./reclaim";
import { loadRootLayers, type ReclaimConfig } from "./project-config";
import { typeInto } from "./send";
import { readServerPid } from "./server-net";
import { defaultPressureDeps, pressurePass } from "./pressure-run";
import { readPressureState, resumeAll } from "./pressure-state";
import { describeAction, machineLine } from "./pressure";
import type { UsageSnapshot } from "./proc-usage";
import { readUsage, USAGE_MAX_AGE_MS } from "./usage-file";
import { sampleUsage } from "./usage-sample";
import { spawnCwd } from "./util";

/** How often the server runs a pass (the same beat as the priority pass). */
export const RECLAIM_PASS_MS = 20_000;

export const reclaimStatePath = () => join(metaDir(), "reclaim.json");

export function readReclaimState(file = reclaimStatePath()): ReclaimState {
  try {
    const raw = parseJson(readFileSync(file, "utf8"));

    if (!isJsonObject(raw) || !isJsonObject(raw.streaks)) return emptyReclaimState();

    const streaks = Object.fromEntries(
      Object.entries(raw.streaks).flatMap(([ws, s]) => {
        const cpu = isJsonObject(s) ? numberField(s, "cpu") : undefined;
        const mem = isJsonObject(s) ? numberField(s, "mem") : undefined;

        return cpu === undefined || mem === undefined ? [] : [[ws, { cpu, mem }] as const];
      }),
    );

    return { at: numberField(raw, "at") ?? 0, streaks };
  } catch {
    return emptyReclaimState();
  }
}

function writeReclaimState(state: ReclaimState, file = reclaimStatePath()): void {
  mkdirSync(dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(state));
  renameSync(tmp, file);
}

export interface ReclaimDeps {
  config: () => ReclaimConfig;
  /** A fresh usage sample, and whether it had an earlier one to measure CPU against; undefined when the process list cannot be read. */
  sample: () => { snapshot: UsageSnapshot; cpuMeasured: boolean } | undefined;
  machine: () => Machine;
  readState: () => ReclaimState;
  writeState: (state: ReclaimState) => void;
  /** Processes never ended: the server and this pass. */
  protectedPids: () => number[];
  kill: (pid: number, signal: NodeJS.Signals) => void;
  alive: (pid: number) => boolean;
  sleep: (ms: number) => Promise<void>;
  record: (ws: string, record: ReclaimRecord) => void;
  /** Type `text` into the workspace's agent; false when it could not. */
  tell: (ws: string, text: string) => boolean;
  now: () => number;
}

export interface ReclaimReport {
  plan: ReclaimPlan;
  reclaimed: { ws: string; reason: Hog["reason"]; pids: number[]; told: boolean }[];
}

/** One pass: sample, count each workspace's streak, and end the heavy trees of the ones over a limit for long enough. */
export async function reclaimPass(deps: ReclaimDeps, dryRun = false): Promise<ReclaimReport | undefined> {
  const config = deps.config();

  if (!config.enabled) {
    deps.writeState({ at: deps.now(), streaks: {} });

    return undefined;
  }

  const sampled = deps.sample();

  if (!sampled) return undefined;

  const plan = planReclaim({ groups: sampled.snapshot.groups, machine: deps.machine(), cpuMeasured: sampled.cpuMeasured, config, state: deps.readState(), now: deps.now() });
  const report: ReclaimReport = { plan, reclaimed: [] };

  if (!dryRun) deps.writeState(plan.state);

  if (dryRun) return report;

  const keep = new Set(deps.protectedPids());

  for (const hog of plan.hogs) {
    // children first, so a parent cannot respawn them; never a protected pid
    const pids = hog.roots.flatMap((r) => r.pids).filter((pid) => pid > 1 && !keep.has(pid));

    pids.forEach((pid) => deps.kill(pid, "SIGTERM"));
    await deps.sleep(config.graceSeconds * 1_000);
    pids.filter(deps.alive).forEach((pid) => deps.kill(pid, "SIGKILL"));

    const told = deps.tell(hog.ws, reclaimMessage(hog, config.samples, RECLAIM_PASS_MS / 1_000));
    deps.record(hog.ws, { kind: "reclaim", at: deps.now(), reason: hog.reason, cpuPercent: Math.round(hog.cpuPercent), memPercent: Math.round(hog.memPercent), procs: pids.length, killed: hog.roots.map((r) => programOf(r.label) ?? "unknown").slice(0, 5), told });
    report.reclaimed.push({ ws: hog.ws, reason: hog.reason, pids, told });
  }

  return report;
}

/** A usage sample taken now, measured against the server's last one when that is recent enough to average over. */
function sampleNow(): { snapshot: UsageSnapshot; cpuMeasured: boolean } | undefined {
  const previous = readUsage();
  const cpuMeasured = previous !== undefined && Date.now() - previous.at < USAGE_MAX_AGE_MS * 2;
  const snapshot = sampleUsage(previous);

  return snapshot ? { snapshot, cpuMeasured } : undefined;
}

export const defaultReclaimDeps = (): ReclaimDeps => ({
  config: () => loadRootLayers().reclaim,
  sample: sampleNow,
  machine: () => ({ cores: availableParallelism(), memKb: totalmem() / 1024 }),
  readState: () => readReclaimState(),
  writeState: (state) => writeReclaimState(state),
  protectedPids: () => [process.pid, process.ppid, ...(readServerPid() === undefined ? [] : [readServerPid()!])],
  kill: (pid, signal) => {
    try {
      process.kill(pid, signal);
    } catch {
      // already gone
    }
  },
  alive: pidAlive,
  sleep: (ms) => Bun.sleep(ms),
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
  now: Date.now,
});

/** `overbridge reclaim [apply [--dry-run]] [--json]`: the streaks the server has counted, or a pass now. */
export async function reclaimCommand(args: readonly string[]): Promise<number> {
  const [action] = args;
  const json = args.includes("--json");

  if (action === "resume") {
    const resumed = resumeAll();
    console.log(resumed.length ? `resumed ${resumed.join(", ")}` : "nothing is asleep");

    return 0;
  }

  if (action === "apply") {
    const dry = args.includes("--dry-run");
    const report = await reclaimPass(defaultReclaimDeps(), dry);

    // the machine-wide loop shares the pass, so one process list serves both
    const machine = await pressurePass(defaultPressureDeps(() => sampleNow()?.snapshot), dry).catch((e: Error) => {
      console.error(`machine pressure pass failed: ${e.message}`);

      return undefined;
    });

    if (machine) {
      const acts = machine.plan.actions.map(describeAction);
      console.log(`machine: ${machineLine(machine.sample)}${acts.length ? `\n  ${acts.join("\n  ")}${machine.dryRun ? " (dry run: nothing done)" : ""}` : ""}`);
    }

    if (!report) {
      console.log("reclaim: off (reclaim.enabled: false) or the process list could not be read; nothing was changed");

      return 0;
    }

    const lines = report.plan.hogs.map((h) => `${h.ws}: ${h.reason} cpu ${Math.round(h.cpuPercent)}% mem ${Math.round(h.memPercent)}%, ${h.roots.length} heavy trees${args.includes("--dry-run") ? " (dry run: nothing ended)" : " ended"}`);
    console.log(json ? JSON.stringify(report, null, 2) : lines.length ? lines.join("\n") : "nothing to reclaim");

    return 0;
  }

  if (action !== undefined && action !== "--json") throw new Error(`overbridge reclaim: unknown action "${action}" (usage: overbridge reclaim [apply [--dry-run] | resume] [--json])`);

  const pressure = readPressureState();
  const state = readReclaimState();
  const rows = Object.entries(state.streaks).map(([ws, s]) => `${ws}: over CPU limit ${s.cpu}, over memory limit ${s.mem} passes in a row`);
  const sleeping = pressure.asleep.map((s) => `${s.ws}: asleep since ${new Date(s.since).toISOString()}: ${s.label.slice(0, 80)}`);
  const last = pressure.last ? `machine: ${machineLine(pressure.last)}` : "machine: not sampled yet";
  console.log(json ? JSON.stringify({ ...state, machine: pressure }, null, 2) : [...rows, ...sleeping, last].join("\n"));

  return 0;
}

/** Run a pass in a detached child, so its `ps` and kills never hold up the server. Resolves to its exit code; a failed spawn rejects. */
export async function startReclaimPass(): Promise<number> {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "reclaim", "apply"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("pass"));
}
