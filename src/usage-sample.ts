import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { listSubagents } from "./agent-state";
import { cachedRead } from "./gauge";
import { metaDir, root, selfCommand } from "./paths";
import { listProcInfo } from "./proc";
import { liveHostOf } from "./proc-tree";
import { formatCpu, formatKb, GroupKind, type ProcNode, type SubagentNode, type UsageGroup, type UsageInput, type UsageSnapshot, usageSnapshot } from "./proc-usage";
import { liveFromLog } from "./live-session";
import { readServerPid } from "./server-net";
import { tryReadState } from "./state";
import { isNumber, isRecord, isString, type Json, spawnCwd } from "./util";

/** How often the server samples usage for the pane titles and the usage view. */
export const USAGE_PASS_MS = 10_000;

/** A snapshot older than this is not shown as current. */
export const USAGE_MAX_AGE_MS = 3 * USAGE_PASS_MS;

export const usagePath = () => join(metaDir(), "usage.json");

const isProcNode = (v: unknown): v is ProcNode =>
  isRecord(v) &&
  isNumber(v.pid) &&
  isString(v.comm) &&
  isString(v.label) &&
  isNumber(v.cpuPercent) &&
  isNumber(v.rssKb) &&
  isNumber(v.elapsedSeconds) &&
  Array.isArray(v.children) &&
  v.children.every(isProcNode);

const isSubagent = (v: unknown): v is SubagentNode => isRecord(v) && isString(v.id) && isString(v.type) && isNumber(v.startedMs);
const GROUP_KINDS: readonly string[] = Object.values(GroupKind);

const isGroup = (v: unknown): v is UsageGroup =>
  isRecord(v) &&
  isString(v.name) &&
  isString(v.kind) &&
  GROUP_KINDS.includes(v.kind) &&
  isNumber(v.cpuPercent) &&
  isNumber(v.rssKb) &&
  isNumber(v.procs) &&
  Array.isArray(v.roots) &&
  v.roots.every(isProcNode) &&
  Array.isArray(v.subagents) &&
  v.subagents.every(isSubagent);

/** A snapshot from parsed JSON; undefined when the shape is wrong. */
function parseUsage(raw: Json): UsageSnapshot | undefined {
  if (!isRecord(raw) || !isNumber(raw.at) || !Array.isArray(raw.groups) || !isRecord(raw.cpuSeconds)) {
    return undefined;
  }

  const groups = raw.groups.flatMap((g) => (isGroup(g) ? [g] : []));
  const cpuSeconds = Object.fromEntries(Object.entries(raw.cpuSeconds).flatMap(([pid, s]) => (isNumber(s) ? [[pid, s] as const] : [])));

  return { at: raw.at, groups, cpuSeconds };
}

export function readUsage(file = usagePath()): UsageSnapshot | undefined {
  try {
    return parseUsage(JSON.parse(readFileSync(file, "utf8")));
  } catch {
    return undefined;
  }
}

/** `readUsage`, read again only when the file changed, for a pane that asks on every poll. */
export const readUsageCached = (file = usagePath()): UsageSnapshot | undefined => cachedRead(file, parseUsage);

/** The snapshot when it is recent enough to show. */
export const freshUsage = (snapshot: UsageSnapshot | undefined, now = Date.now()): UsageSnapshot | undefined =>
  snapshot && now - snapshot.at < USAGE_MAX_AGE_MS ? snapshot : undefined;

export function writeUsage(snapshot: UsageSnapshot, file = usagePath()) {
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(snapshot) + "\n");
  renameSync(tmp, file);
}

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
    liveHost: live && liveHostOf({ procs, root: rootDir, session: live.session, liveKind: live.kind, liveReachable: live.reachable, isLiveExe: live.isLiveExe })?.pid,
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

    return 0;
  }

  console.log(args.includes("--json") ? JSON.stringify(snapshot.groups, null, 2) : formatUsage(snapshot));

  return 0;
}

/** Sample in a detached child, so its `ps` never holds up the server. Resolves to its exit code. */
export async function startUsagePass(): Promise<number> {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "usage", "sample"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return proc.exited;
}
