import { mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { cpus } from "node:os";
import { join } from "node:path";
import { cpuBusyPercent, cpuTimes, effectiveCpuPercent } from "./check-queue";
import { metaDir } from "./paths";
import { type AgentGate, loadRootLayers } from "./project-config";

/**
 * `overbridge agent-gate`: the PreToolUse hook on Claude's `Agent` tool. A mob review fans out a subagent per persona
 * in every workspace at once; this holds each new subagent until fewer than `max-running` run across the machine and
 * the CPU has room, so the panel queues like checks do. After `wait-seconds` it refuses, and Claude retries later.
 */

/** A subagent marker older than this is a leak (a session killed before its SubagentStop), not a running agent. */
const RUNNING_MAX_MS = 3600_000;

/** A start this gate allowed counts until its SubagentStart writes the marker. */
const RESERVE_MS = 15_000;
const LOCK_STALE_MS = 10_000;
const POLL_MS = 2_000;
const CPU_WINDOW_MS = 500;

export const GateVerdict = { Start: "start", Slots: "slots", Cpu: "cpu" } as const;

export type GateVerdict = (typeof GateVerdict)[keyof typeof GateVerdict];

export interface GateInput {
  /** Subagents running across every workspace, from their markers. */
  running: number;
  /** Starts allowed in the last `RESERVE_MS` whose marker may not be written yet. */
  reserved: number;
  /** How busy every core was over the last sample; undefined when it could not be measured. */
  cpuPercent: number | undefined;
  cores: number;
  settings: AgentGate;
}

/** Whether a new subagent starts now. An idle machine always starts one, since outside load can stay high for hours. */
export function agentGateFor(input: GateInput): GateVerdict {
  const active = input.running + input.reserved;

  if (!input.settings.enabled || active === 0) {
    return GateVerdict.Start;
  }

  if (active >= input.settings.maxRunning) {
    return GateVerdict.Slots;
  }

  // each reserved start counts a core: it is too new to show in the sample
  const busy = input.cpuPercent === undefined ? undefined : effectiveCpuPercent(input.cpuPercent, input.reserved, input.cores);

  return busy !== undefined && busy >= input.settings.maxCpuPercent ? GateVerdict.Cpu : GateVerdict.Start;
}

/** Why a subagent is still waiting, or was refused, in words Claude can act on. */
export function gateMessage(verdict: GateVerdict, input: GateInput, waitedSeconds: number): string {
  const active = input.running + input.reserved;
  const cpu = input.cpuPercent === undefined ? "unknown" : `${Math.round(input.cpuPercent)}%`;
  const why = verdict === GateVerdict.Slots ? `${active} subagents already run across the workspaces (max ${input.settings.maxRunning})` : `the CPU is ${cpu} busy (max ${input.settings.maxCpuPercent}%)`;

  return `overbridge agent gate: waited ${waitedSeconds}s and ${why}. Start fewer subagents at once, or retry this one after the others finish.`;
}

const gateDir = () => join(metaDir(), "agent-gate");
const lockPath = () => join(gateDir(), ".lock");

/** Files in `dir` (not dot files) younger than `maxMs`. */
function youngFiles(dir: string, maxMs: number, now: number): number {
  try {
    return readdirSync(dir).filter((f) => {
      if (f.startsWith(".")) {
        return false;
      }

      try {
        return now - statSync(join(dir, f)).mtimeMs < maxMs;
      } catch {
        return false;
      }
    }).length;
  } catch {
    return 0;
  }
}

/** Running subagents of every workspace: the markers in `<meta>/agent/<ws>.sub/`. */
export function runningAgents(meta: string, now: number): number {
  const agentDir = join(meta, "agent");

  try {
    return readdirSync(agentDir)
      .filter((d) => d.endsWith(".sub"))
      .reduce((total, d) => total + youngFiles(join(agentDir, d), RUNNING_MAX_MS, now), 0);
  } catch {
    return 0;
  }
}

/** Take the gate's lock (an atomic mkdir), breaking one a crashed hook left. False while another hook holds it. */
function lock(now: number): boolean {
  mkdirSync(gateDir(), { recursive: true });

  try {
    mkdirSync(lockPath());

    return true;
  } catch {
    try {
      if (now - statSync(lockPath()).mtimeMs > LOCK_STALE_MS) {
        rmSync(lockPath(), { recursive: true, force: true });
      }
    } catch {
      // released while we looked
    }

    return false;
  }
}

const unlock = () => rmSync(lockPath(), { recursive: true, force: true });

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function cpuNow(): Promise<number | undefined> {
  const before = cpuTimes();
  await sleep(CPU_WINDOW_MS);

  return cpuBusyPercent(before, cpuTimes(), cpus().length);
}

/** Wait for room; resolves with the refusal to show Claude, or undefined once the subagent may start. */
export async function waitForGate(settings: AgentGate = loadRootLayers().agentGate, now: () => number = Date.now): Promise<string | undefined> {
  const start = now();
  const meta = metaDir();

  for (;;) {
    const cpuPercent = await cpuNow();

    if (lock(now())) {
      try {
        const input: GateInput = { running: runningAgents(meta, now()), reserved: youngFiles(gateDir(), RESERVE_MS, now()), cpuPercent, cores: cpus().length, settings };
        const verdict = agentGateFor(input);

        if (verdict === GateVerdict.Start) {
          writeFileSync(join(gateDir(), `${process.pid}-${now()}`), "");

          return undefined;
        }

        const waitedSeconds = Math.round((now() - start) / 1000);

        if (waitedSeconds >= settings.waitSeconds) {
          return gateMessage(verdict, input, waitedSeconds);
        }
      } finally {
        unlock();
      }
    }

    await sleep(POLL_MS);
  }
}

/** The hook: exit 2 with the reason refuses the `Agent` call; exit 0 lets it start. */
export async function agentGateMain(): Promise<number> {
  try {
    await Bun.stdin.text();
    const refusal = await waitForGate();

    if (refusal) {
      console.error(refusal);

      return 2;
    }

    return 0;
  } catch (e) {
    // the gate only paces agents: a gate that cannot run must not stop work
    console.error(`overbridge agent gate: skipped (${e instanceof Error ? e.message : String(e)})`);

    return 0;
  }
}
