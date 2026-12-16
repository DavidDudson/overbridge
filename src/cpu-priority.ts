import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cachedRead } from "./gauge";
import { metaDir } from "./paths";
import { isBoolean, isNumber, isRecord, isString, type Json } from "./util";

/** The environment variable a workspace's agent and apps start with. */
export const WORKSPACE_ENV = "OVERBRIDGE_NAME";

/** What one pass found and set for a workspace. */
export interface WorkspacePriority {
  class: string;
  nice: number;
  background: boolean;
  /** How many processes belong to it. */
  procs: number;
  /** Processes still at a lower class's nice after the class rose; only a restart lowers it. */
  stuck: number;
  /** The processes this pass left in Darwin background, so a later pass can take them out. */
  backgroundPids: number[];
}

export interface PriorityReport {
  at: number;
  workspaces: Record<string, WorkspacePriority>;
}

export const priorityReportPath = () => join(metaDir(), "cpu-priority.json");

const isPidList = (v: unknown): v is number[] => Array.isArray(v) && v.every((n) => isNumber(n));

const isWorkspacePriority = (v: unknown): v is WorkspacePriority =>
  isRecord(v) && isString(v.class) && isNumber(v.nice) && isBoolean(v.background) && isNumber(v.procs) && isNumber(v.stuck) && isPidList(v.backgroundPids);

export const emptyReport = (): PriorityReport => ({ at: 0, workspaces: {} });

/** A report from parsed JSON, keeping only the well-formed workspace entries; undefined when the shape is wrong. */
function parseReport(raw: Json): PriorityReport | undefined {
  if (!isRecord(raw) || !isNumber(raw.at) || !isRecord(raw.workspaces)) {
    return undefined;
  }

  return { at: raw.at, workspaces: Object.fromEntries(Object.entries(raw.workspaces).flatMap(([ws, w]) => (isWorkspacePriority(w) ? [[ws, w] as const] : []))) };
}

/** The last pass's report; an empty one when the file is missing or unreadable, so a bad file only loses hints. */
export function readPriorityReport(file = priorityReportPath()): PriorityReport {
  try {
    return parseReport(JSON.parse(readFileSync(file, "utf8"))) ?? emptyReport();
  } catch {
    return emptyReport();
  }
}

/** `readPriorityReport`, read again only when the file changed, for a pane that asks on every poll. */
export const readPriorityReportCached = (file = priorityReportPath()): PriorityReport => cachedRead(file, parseReport) ?? emptyReport();
