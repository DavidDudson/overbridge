import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { loadavg } from "node:os";
import { join } from "node:path";
import { type HistoryStore, fileStore } from "./history";
import { type MachineRaw, readMachine, sampleOf } from "./machine-load";
import { metaDir } from "./paths";
import { rootPerf } from "./perf-deps";
import type { UsageSnapshot } from "./proc-usage";
import { USAGE_PASS_MS } from "./usage-file";
import { isNumber, isRecord, type Json } from "./util";
import { baselineFor, MACHINE_KEY, machineRecord, recordDue, workspaceRecords } from "./usage-series";

/**
 * Records the usage series (`src/usage-series.ts`) from a usage pass. The pass already scanned the processes, so this reads the
 * machine files once and appends one line per workspace; the server's one usage timer drives it, and the agent hook never loads this.
 */

/** Each series file is cut to its newest half past this size: about a month of one workspace's minutes. */
export const USAGE_MAX_BYTES = 3 * 1024 * 1024;

export const usageHistoryDir = () => join(metaDir(), "usage-history");

/** The usage series store: workspace names and `@machine` as keys, in a folder of their own so they never crowd out the workspace history. */
export const usageStore = (dir = usageHistoryDir()): HistoryStore => fileStore(dir, USAGE_MAX_BYTES);

/** What the last record left behind: when it was written, and the machine read it took, the CPU baseline for the next. */
interface RecordState {
  at: number;
  raw?: MachineRaw | undefined;
}

const statePath = () => join(metaDir(), "usage-record.json");

const RAW_NUMBERS = ["at", "memTotalKb", "memAvailKb", "swapTotalKb", "swapFreeKb"] as const;

/** A machine read from parsed JSON; undefined when a field is missing, so a bad file means no CPU baseline. */
function parseRaw(v: Json | undefined): MachineRaw | undefined {
  if (!isRecord(v) || !isRecord(v.cpu) || !isNumber(v.cpu.busy) || !isNumber(v.cpu.total)) return undefined;

  const [at, memTotalKb, memAvailKb, swapTotalKb, swapFreeKb] = RAW_NUMBERS.map((k) => v[k]);

  if (!isNumber(at) || !isNumber(memTotalKb) || !isNumber(memAvailKb) || !isNumber(swapTotalKb) || !isNumber(swapFreeKb)) return undefined;

  return { at, cpu: { busy: v.cpu.busy, total: v.cpu.total }, memTotalKb, memAvailKb, swapTotalKb, swapFreeKb };
}

function readRecordState(file: string): RecordState | undefined {
  try {
    const v: Json = JSON.parse(readFileSync(file, "utf8"));

    return isRecord(v) && isNumber(v.at) ? { at: v.at, raw: parseRaw(v.raw) } : undefined;
  } catch {
    return undefined;
  }
}

function writeRecordState(file: string, state: RecordState) {
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(state) + "\n", { mode: 0o600 });
  renameSync(tmp, file);
}

/** Everything a record needs from outside, injectable for tests. */
export interface RecordDeps {
  store: HistoryStore;
  stateFile: string;
  intervalMs: number;
  readMachine: (now: number) => MachineRaw;
  load1: () => number | undefined;
}

export const defaultRecordDeps = (): RecordDeps => ({
  store: usageStore(),
  stateFile: statePath(),
  intervalMs: Math.max(rootPerf().usageIntervalSeconds, USAGE_PASS_MS / 1000) * 1000,
  readMachine,
  load1: () => loadavg()[0],
});

/** Append this snapshot's samples when an interval has passed since the last. Returns whether it did. */
export function recordUsage(snapshot: UsageSnapshot, deps: RecordDeps = defaultRecordDeps()): boolean {
  const last = readRecordState(deps.stateFile);

  if (!recordDue(last?.at, snapshot.at, deps.intervalMs, USAGE_PASS_MS)) return false;

  const raw = deps.readMachine(snapshot.at);
  const sample = sampleOf(raw, baselineFor(last?.raw, snapshot.at, deps.intervalMs));
  deps.store.append(MACHINE_KEY, machineRecord(sample, deps.load1()));

  for (const [ws, rec] of workspaceRecords(snapshot)) deps.store.append(ws, rec);

  writeRecordState(deps.stateFile, { at: snapshot.at, raw });

  return true;
}
