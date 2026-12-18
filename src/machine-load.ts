import { existsSync, readFileSync } from "node:fs";
import { cpus, totalmem } from "node:os";

/**
 * What the whole machine is doing, as one sample: CPU busy share over all cores, memory in use, swap in use and swap traffic,
 * and (Linux) the kernel's pressure-stall numbers, the best signal there is. The parsers are pure; `readMachine` reads the files.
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

/** `cpu  user nice system idle iowait irq softirq steal ...` of /proc/stat. */
function parseProcStat(text: string): CpuTimes | undefined {
  const line = text.split("\n").find((l) => l.startsWith("cpu "));

  if (!line) return undefined;

  const f = line.trim().split(/\s+/).slice(1).map(Number);

  if (f.length < 4 || f.some(Number.isNaN)) return undefined;

  const idle = (f[3] ?? 0) + (f[4] ?? 0);
  // guest time is already inside user and nice
  const total = f.slice(0, 8).reduce((a, b) => a + b, 0);

  return { busy: total - idle, total };
}

/** /proc/meminfo as a kB map. */
function parseMeminfo(text: string): Record<string, number> {
  return Object.fromEntries(text.split("\n").flatMap((l) => {
    const m = /^(\w+):\s+(\d+)/.exec(l);

    return m ? [[m[1]!, Number(m[2])] as const] : [];
  }));
}

/** `pswpin` plus `pswpout` of /proc/vmstat. */
function parseVmstatSwap(text: string): number | undefined {
  const get = (k: string) => new RegExp(`^${k} (\\d+)$`, "m").exec(text)?.[1];
  const [i, o] = [get("pswpin"), get("pswpout")];

  return i === undefined || o === undefined ? undefined : Number(i) + Number(o);
}

/** One /proc/pressure file: the avg10 of its `some` and `full` lines. */
function parsePressure(text: string): { some: number; full: number } | undefined {
  const avg = (kind: string) => Number(new RegExp(`^${kind} avg10=([\\d.]+)`, "m").exec(text)?.[1] ?? Number.NaN);
  const some = avg("some");

  return Number.isNaN(some) ? undefined : { some, full: Number.isNaN(avg("full")) ? 0 : avg("full") };
}

const read = (file: string): string | undefined => {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return undefined;
  }
};

/** Cumulative CPU time: /proc/stat, or the `os` counters where it is missing. */
function readCpu(): { busy: number; total: number } {
  const stat = read("/proc/stat");
  const fromStat = stat ? parseProcStat(stat) : undefined;
  const times = cpus().reduce((a, c) => ({ idle: a.idle + c.times.idle, total: a.total + Object.values(c.times).reduce((x, y) => x + y, 0) }), { idle: 0, total: 0 });

  return fromStat ?? { busy: times.total - times.idle, total: times.total };
}

/** Read the machine now: /proc on Linux, `os` elsewhere (no swap traffic or PSI there). */
export function readMachine(now = Date.now()): MachineRaw {
  const cpu = readCpu();
  const info = existsSync("/proc/meminfo") ? parseMeminfo(read("/proc/meminfo") ?? "") : {};
  const vm = read("/proc/vmstat");

  const pressure = (name: string) => {
    const text = read(`/proc/pressure/${name}`);

    return text ? parsePressure(text) : undefined;
  };

  const [pc, pm, pi] = [pressure("cpu"), pressure("memory"), pressure("io")];

  return {
    at: now,
    cpu,
    memTotalKb: info.MemTotal ?? totalmem() / 1024,
    // off Linux os.freemem() counts caches as used (a healthy Mac reads 95%+), so memory is treated as unknown there
    memAvailKb: info.MemAvailable ?? totalmem() / 1024,
    swapTotalKb: info.SwapTotal ?? 0,
    swapFreeKb: info.SwapFree ?? 0,
    swapPages: vm ? parseVmstatSwap(vm) : undefined,
    psi: pm ? { cpu: pc?.some ?? 0, memory: pm.some, memoryFull: pm.full, io: pi?.some ?? 0 } : undefined,
  };
}

/** A sample from this read and the one before it. */
export function sampleOf(now: MachineRaw, before: MachineRaw | undefined): MachineSample {
  const dt = before ? (now.at - before.at) / 1000 : 0;
  const total = before ? now.cpu.total - before.cpu.total : 0;
  const cpuPercent = before && total > 0 ? Math.min(100, Math.max(0, ((now.cpu.busy - before.cpu.busy) / total) * 100)) : undefined;
  const swapRate = before && dt > 0 && now.swapPages !== undefined && before.swapPages !== undefined ? Math.max(0, (now.swapPages - before.swapPages) / dt) : undefined;
  const used = now.memTotalKb > 0 ? ((now.memTotalKb - now.memAvailKb) / now.memTotalKb) * 100 : 0;

  return {
    at: now.at,
    cpuPercent,
    memUsedPercent: used,
    memAvailKb: now.memAvailKb,
    memTotalKb: now.memTotalKb,
    swapUsedPercent: now.swapTotalKb > 0 ? ((now.swapTotalKb - now.swapFreeKb) / now.swapTotalKb) * 100 : 0,
    swapRate,
    psi: now.psi,
  };
}
