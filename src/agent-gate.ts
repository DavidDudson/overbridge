import { mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { cpus } from "node:os";
import { join } from "node:path";
import { effectiveCpuPercent } from "./check-queue";
import { metaDir } from "./paths";
import { hookWorkspace, recordHookTiming, startHookTimer } from "./hook-timing";
import type { HookOutcome } from "./history";
import { isRecord, isString } from "./util";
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

/** The ages in ms of the files in `dir` (not dot files). */
function fileAges(dir: string, now: number): number[] {
  try {
    return readdirSync(dir).flatMap((f) => {
      if (f.startsWith(".")) {
        return [];
      }

      try {
        return [now - statSync(join(dir, f)).mtimeMs];
      } catch {
        // removed while we listed
        return [];
      }
    });
  } catch {
    return [];
  }
}

/** Reservations still live: files in the gate folder younger than `RESERVE_MS` (older ones wait to be pruned under the lock). */
const reservedCount = (now: number): number => fileAges(gateDir(), now).filter((age) => age < RESERVE_MS).length;

/** Remove the reservations older than `RESERVE_MS`: their subagent has written its own marker, or never started. */
function pruneReservations(now: number) {
  try {
    readdirSync(gateDir())
      .filter((f) => !f.startsWith("."))
      .forEach((f) => {
        try {
          if (now - statSync(join(gateDir(), f)).mtimeMs >= RESERVE_MS) {
            rmSync(join(gateDir(), f), { force: true });
          }
        } catch {
          // removed while we listed
        }
      });
  } catch {
    // no reservations yet
  }
}

/** Running subagents of every workspace, from the markers in `<meta>/agent/<ws>.sub/`. */
export function runningAgents(meta: string, now: number): number {
  const agentDir = join(meta, "agent");

  try {
    return readdirSync(agentDir)
      .filter((d) => d.endsWith(".sub"))
      .flatMap((d) => fileAges(join(agentDir, d), now))
      .filter((age) => age < RUNNING_MAX_MS).length;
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
  } catch (e) {
    // only a held lock waits; any other failure (a read-only or full disk) ends the hook, which then lets the call start
    if (!(e instanceof Error && "code" in e && e.code === "EEXIST")) {
      throw e;
    }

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

async function cpuNow(): Promise<number | undefined> {
  // loaded here: only a gate with something running to weigh pays for the sample
  const { cpuBusyPercent, cpuTimes } = await import("./check-queue");
  const before = cpuTimes();
  await Bun.sleep(CPU_WINDOW_MS);

  return cpuBusyPercent(before, cpuTimes(), cpus().length);
}

/** Whether the verdict can depend on the CPU: with the gate off or nothing running it always starts, and with every slot taken it never does. */
export const needsCpu = (input: Pick<GateInput, "running" | "reserved" | "settings">): boolean => {
  const active = input.running + input.reserved;

  return input.settings.enabled && active > 0 && active < input.settings.maxRunning;
};

/** Wait for room; resolves with the refusal to show Claude, or undefined once the subagent may start. */
export async function waitForGate(settings: AgentGate = loadRootLayers().agentGate, now: () => number = Date.now): Promise<string | undefined> {
  const start = now();
  const meta = metaDir();
  mkdirSync(gateDir(), { recursive: true });

  // set once a decision under the lock found it needed a sample that the lock-free count had not
  let sampleAnyway = false;

  // the loop ends on a start, or once waitSeconds have passed, whether or not the lock was free
  for (;;) {
    // a lock-free count decides whether the 500 ms sample is worth taking: an idle machine starts at once
    const counts = { running: runningAgents(meta, now()), reserved: reservedCount(now()), settings };
    const sampled = sampleAnyway || needsCpu(counts);
    const cpuPercent = sampled ? await cpuNow() : undefined;
    const waitedSeconds = Math.round((now() - start) / 1000);

    if (lock(now())) {
      try {
        pruneReservations(now());
        // a reservation counts until it expires, even once its marker is written: a start is never matched to its marker,
        // and counting it twice for a few seconds only delays the next start
        const input: GateInput = { running: runningAgents(meta, now()), reserved: reservedCount(now()), cpuPercent, cores: cpus().length, settings };

        // the count moved between the first read and the lock: sample, then decide again
        if (!sampled && needsCpu(input)) {
          sampleAnyway = true;

          continue;
        }

        const verdict = agentGateFor(input);

        if (verdict === GateVerdict.Start) {
          writeFileSync(join(gateDir(), `${process.pid}-${now()}`), "");

          return undefined;
        }

        if (waitedSeconds >= settings.waitSeconds) {
          return gateMessage(verdict, input, waitedSeconds);
        }
      } finally {
        unlock();
      }
    } else if (waitedSeconds >= settings.waitSeconds) {
      return `overbridge agent gate: waited ${waitedSeconds}s for the gate's lock (${lockPath()}). Retry this subagent later.`;
    }

    await Bun.sleep(POLL_MS);
  }
}

/**
 * Whether the hook input comes from inside a subagent (it names the agent). Such a call never waits: its parent holds a
 * slot already, and a parent waiting on a child the gate holds back would deadlock once every slot is a parent.
 */
export function fromSubagent(raw: string): boolean {
  try {
    const input: unknown = JSON.parse(raw);

    return isRecord(input) && isString(input.agent_id) && input.agent_id !== "";
  } catch {
    return false;
  }
}

/** `--wait-seconds <n>`: the wait the session's hook timeout allows; undefined when absent or not a positive number. */
export function waitArg(args: readonly string[]): number | undefined {
  const at = args.indexOf("--wait-seconds");
  const n = at < 0 ? NaN : Number(args[at + 1]);

  return Number.isInteger(n) && n > 0 ? n : undefined;
}

/** A wait this long gets a message when it ends. */
export const WAIT_NOTICE_MS = 3_000;

/** What Claude shows the user when the gate held a subagent back and then let it start. */
export const waitNotice = (waitedMs: number): string => `overbridge agent gate: this subagent waited ${Math.round(waitedMs / 1000)}s for a free slot (every workspace's subagents share one limit), then started.`;

/** The hook: exit 2 with the reason refuses the `Agent` call; exit 0 lets it start. */
export async function agentGateMain(args: readonly string[] = []): Promise<number> {
  const timer = startHookTimer("agent-gate");
  let outcome: HookOutcome = "ok";
  let code = 0;

  try {
    timer.payload("PreToolUse", "Agent");

    // a subagent's own Agent call is not gated, but it is still a run worth timing
    if (!fromSubagent(await timer.run("stdin", () => Bun.stdin.text()))) {
      const settings = timer.run("config", () => loadRootLayers().agentGate);
      const allowed = waitArg(args);
      const waitStart = Date.now();
      const refusal = await timer.run("wait", () => waitForGate({ ...settings, waitSeconds: Math.min(settings.waitSeconds, allowed ?? settings.waitSeconds) }));
      const waited = Date.now() - waitStart;

      if (refusal) {
        console.error(refusal);
        outcome = "block";
        code = 2;
      } else if (waited >= WAIT_NOTICE_MS) {
        // a wait that ended in a start still held the tool call: say so, so a deliberate wait does not look like a hang
        console.log(JSON.stringify({ systemMessage: waitNotice(waited) }));
      }
    }
  } catch (e) {
    // the gate only paces agents: a gate that cannot run must not stop work
    outcome = "error";
    console.error(`overbridge agent gate: skipped (${e instanceof Error ? e.message : String(e)})`);
  }

  recordHookTiming(hookWorkspace(), timer.finish(outcome));

  return code;
}
