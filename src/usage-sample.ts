import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { listSubagents } from "./agent-state";
import { metaDir, root, selfCommand } from "./paths";
import { readUsage, USAGE_MAX_AGE_MS, writeUsage } from "./usage-file";
import { listProcInfo } from "./proc";
import { liveHostOf } from "./proc-tree";
import { formatCpu, formatKb, type UsageGroup, type UsageInput, type UsageSnapshot, usageSnapshot } from "./proc-usage";
import { liveFromLog } from "./live-session";
import { readServerPid } from "./server-net";
import { recordUsage } from "./usage-record";
import { tryReadState } from "./state";
import { spawnCwd } from "./util";

/** Sample every process now; `previous` turns CPU seconds into shares. Undefined when the process list cannot be read. */
export function sampleUsage(previous: UsageSnapshot | undefined): UsageSnapshot | undefined {
  const procs = listProcInfo();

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

/** How long `overbridge usage` waits between its own two samples when there is no recent one to compare with. */
const BASELINE_MS = 1_000;

/** A sample with CPU shares: against the server's last one when recent, else against a sample of its own a second ago. */
function sampleWithBaseline(): UsageSnapshot | undefined {
  const previous = readUsage();

  if (comparable(previous, Date.now())) {
    return sampleUsage(previous);
  }

  // Linux gives no CPU share from one sample, so take two
  const first = sampleUsage(undefined);
  Bun.sleepSync(BASELINE_MS);

  return sampleUsage(first);
}

/** One row per group: name, kind, processes, CPU and memory. */
export function formatUsage(snapshot: UsageSnapshot): string {
  const row = (g: UsageGroup) => [g.name, g.kind, String(g.procs), formatCpu(g.cpuPercent), formatKb(g.rssKb), g.subagents.length ? String(g.subagents.length) : ""];
  const header = ["group", "kind", "procs", "cpu", "mem", "subagents"];
  const body = snapshot.groups.map(row);
  const widths = header.map((h, i) => Math.max(h.length, ...body.map((r) => (r[i] ?? "").length)));
  const line = (cells: string[]) => cells.map((c, i) => c.padEnd(widths[i] ?? 0)).join("  ").trimEnd();

  return [line(header), ...body.map(line)].join("\n");
}

/** `overbridge usage [sample] [--json]`: sample now (`sample` also writes `usage.json`) and print each group. */
export function usageCommand(args: readonly string[]): number {
  const snapshot = args.includes("sample") ? sampleUsage(readUsage()) : sampleWithBaseline();

  if (!snapshot) {
    throw new Error("overbridge usage: could not list processes (ps failed or timed out)");
  }

  if (args.includes("sample")) {
    writeUsage(snapshot);

    try {
      recordUsage(snapshot);
    } catch (e) {
      // the series is a view: a failing append never fails the pass that writes usage.json
      process.stderr.write(`overbridge usage: could not record samples: ${e instanceof Error ? e.message : String(e)}\n`);
    }

    return 0;
  }

  console.log(args.includes("--json") ? JSON.stringify(snapshot.groups, null, 2) : formatUsage(snapshot));

  return 0;
}

/** Sample in a detached child, so its `ps` never holds up the server. Resolves to its exit code. */
export async function startUsagePass(): Promise<number> {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "usage", "sample"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("pass"));
}
