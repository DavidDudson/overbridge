import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { cachedRead } from "./gauge";
import { metaDir } from "./paths";
import { GroupKind, type ProcNode, type SubagentNode, type UsageGroup, type UsageSnapshot } from "./proc-usage";
import { isNumber, isRecord, isString, type Json } from "./util";

/** `<meta>/usage.json`: the server's last usage sample, read by the top panels and the @perf procs view. */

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

/** Written 0600: it holds every workspace process's command line. */
export function writeUsage(snapshot: UsageSnapshot, file = usagePath()) {
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(snapshot) + "\n", { mode: 0o600 });
  renameSync(tmp, file);
}
