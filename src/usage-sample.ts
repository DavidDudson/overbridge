import { listSubagents } from "./agent-state";
import { metaDir, root } from "./paths";
import { readUsage, USAGE_MAX_AGE_MS, writeUsage } from "./usage-file";
import { listProcInfo, type ProcInfo } from "./proc";
import { liveHostOf } from "./proc-tree";
import { type UsageInput, type UsageSnapshot, usageSnapshot } from "./proc-usage";
import { liveFromLog } from "./live-session";
import { readServerPid } from "./server-net";
import { recordUsage } from "./usage-record";
import { tryReadState } from "./state";

/** Sample every process now (or `procs`, a list the caller already read); `previous` turns CPU seconds into shares. Undefined when the process list cannot be read. */
export function sampleUsage(previous: UsageSnapshot | undefined, procs: ProcInfo[] | undefined = listProcInfo()): UsageSnapshot | undefined {

  if (!procs) {
    return undefined;
  }

  const rootDir = root();
  const meta = metaDir();
  const live = liveFromLog();
  const read = tryReadState();
  const now = Date.now();

  const input: UsageInput = {
    procs,
    root: rootDir,
    serverPid: readServerPid(),
    liveHost: live && liveHostOf({ procs, root: rootDir, session: live.session })?.pid,
    known: new Set(Object.keys(read.state.workspaces)),
    subagents: (ws) => listSubagents(meta, ws, now),
    now,
  };

  if (comparable(previous, now)) {
    input.previous = previous;
  }

  return usageSnapshot(input);
}

/** A sample too old to compare against would average the CPU share over minutes. */
const comparable = (previous: UsageSnapshot | undefined, now: number): previous is UsageSnapshot => previous !== undefined && now - previous.at < USAGE_MAX_AGE_MS * 2;

/** A usage snapshot and whether it had an earlier one to measure CPU against. */
export interface UsageSample {
  snapshot: UsageSnapshot;
  cpuMeasured: boolean;
}

/** A sample taken now (from `procs` when the caller already read them), measured against the server's last one when that is recent enough to average over. */
export function sampleMeasured(procs?: ProcInfo[]): UsageSample | undefined {
  const previous = readUsage();
  const cpuMeasured = previous !== undefined && Date.now() - previous.at < USAGE_MAX_AGE_MS * 2;
  const snapshot = sampleUsage(previous, procs);

  return snapshot ? { snapshot, cpuMeasured } : undefined;
}

/** Write `usage.json` and append the series. */
export function storeSample(snapshot: UsageSnapshot): void {
  writeUsage(snapshot);

  try {
    recordUsage(snapshot);
  } catch (e) {
    // the series is a view: a failing append never fails the pass that writes usage.json
    process.stderr.write(`overbridge usage: could not record samples: ${e instanceof Error ? e.message : String(e)}\n`);
  }
}

