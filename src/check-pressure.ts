
import { type WaitsMs } from "./wait-cause";

/** One hour of the day's check traffic. */
interface HourPressure {
  hour: number;
  runs: number;
  /** Runs that queued at all. */
  waited: number;
  queuedMs: number;
  maxQueuedMs: number;
  /** Sum of the queue depths of the runs that waited; divide by `waited` for the mean. */
  depthSum: number;
  maxDepth: number;
  capMs: number;
  gateMs: number;
  /** Recorded wait by cause. */
  waitsMs: WaitsMs;
  /** Wait with no recorded cause: older records, or the part a run did not measure. */
  unattributedMs: number;
  untrackedMs: number;
}

export interface CheckPressure {
  /** The `max-parallel` cap the split used; undefined when none was known, and then there is no cap/gate split. */
  maxParallel?: number;
  runs: number;
  waited: number;
  queuedMs: number;
  maxDepth: number;
  capMs: number;
  gateMs: number;
  /** Recorded wait by cause. */
  waitsMs: WaitsMs;
  /** Wait with no recorded cause: older records, or the part a run did not measure. */
  unattributedMs: number;
  untrackedMs?: number;
  /** Hours of the day (0-23) that had any run, in order. */
  hours: HourPressure[];
}

export const emptyPressure = (): CheckPressure => ({ runs: 0, waited: 0, queuedMs: 0, maxDepth: 0, capMs: 0, gateMs: 0, waitsMs: {}, unattributedMs: 0, untrackedMs: 0, hours: [] });
