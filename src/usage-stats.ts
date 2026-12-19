
import type { WorkingHours } from "./working-hours";
import { type LimitSampleRecord, type LimitStats, type MachineSampleRecord, type MachineStats, type Stat, type UsageSampleRecord } from "./usage-series";

/** Every workspace's samples and the machine's, read once for all windows. */
export interface Series {
  workspaces: Map<string, UsageSampleRecord[]>;
  machine: MachineSampleRecord[];
  /** Claude's usage limits (`@limits`). */
  limits: LimitSampleRecord[];
}

/** One workspace over a window, with its newest sample as "now". */
export interface UsageRow {
  ws: string;
  samples: number;
  coveredMs: number;
  memKb: Stat;
  cpu: Stat;
  procsMax: number;
  lastAt: number;
  lastMemKb: number;
  lastCpu: number;
  lastProcs: number;
}

/** The machine over a window, with bucketed series (null where no sample falls) for the sparkline rows. */
export interface MachineView {
  stats: MachineStats;
  from: number;
  to: number;
  cpu: (number | null)[];
  mem: (number | null)[];
  load: (number | null)[];
  stall: (number | null)[];
}

/** Claude's usage limits over a window: each open window's fold and a bucketed series for a sparkline. Both windows are unset with no sample. */
export interface LimitsView {
  from: number;
  to: number;
  fiveHour?: LimitStats;
  weekly?: LimitStats;
  fiveHourSeries: (number | null)[];
  weeklySeries: (number | null)[];
  workingHours?: WorkingHours;
}

/** Whether a limits view has anything to show. */
export const hasLimits = (v: LimitsView | undefined): v is LimitsView => v !== undefined && (v.fiveHour !== undefined || v.weekly !== undefined);
