/**
 * What the whole machine is doing, as one sample: CPU busy share over all cores, memory in use, swap in use and swap traffic,
 * and (Linux) the kernel's pressure-stall numbers, the best signal there is.
 */

/** Cumulative CPU time, in any unit, since boot. */
interface CpuTimes {
  busy: number;
  total: number;
}

/** What one read of the machine gives; a sample needs the one before it for CPU and swap rates. */
export interface MachineRaw {
  at: number;
  cpu: CpuTimes;
  memTotalKb: number;
  memAvailKb: number;
  swapTotalKb: number;
  swapFreeKb: number;
  /** Pages swapped in plus out since boot; undefined off Linux. */
  swapPages?: number | undefined;
  psi?: Psi | undefined;
}

/** PSI "some" (a task waited) and "full" (every task waited) averages over 10 s, percent. */
export interface Psi {
  cpu: number;
  memory: number;
  memoryFull: number;
  io: number;
}

export interface MachineSample {
  at: number;
  /** Busy share of every core, percent; undefined on a first sample. */
  cpuPercent?: number | undefined;
  memUsedPercent: number;
  memAvailKb: number;
  memTotalKb: number;
  swapUsedPercent: number;
  /** Pages swapped in plus out per second since the last sample; undefined on a first sample. */
  swapRate?: number | undefined;
  psi?: Psi | undefined;
}

