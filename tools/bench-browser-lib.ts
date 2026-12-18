/**
 * The pure parts of `just browser-bench`: reading /proc, the budgets of the browser panel and their evaluation.
 * The numbers are the budgets of the epic "browser panel that replaces the diff pane" (#681).
 */

export interface Report {
  /** Which backend and display the run used: a headed window or `--headless=new`. */
  mode: "headed" | "headless";
  chromium: string;
  /** Browser processes found before anything was started, with no app open. */
  procsNoApp: number;
  /** Spawn to a page target that has loaded the app url. */
  readyMs: number;
  procs: number;
  /** Proportional set size of the whole browser tree. */
  pssMb: number;
  /** CPU of the whole browser tree over the idle window, in percent of one core. */
  idleCpuPct: number;
}

export interface Budget {
  metric: keyof Omit<Report, "mode" | "chromium">;
  max: number;
  note: string;
}

/** Budgets of the browser panel (epic #681); the swap and Claude-in-Chrome rows join with the layers that can measure them. */
export const BUDGETS: readonly Budget[] = [
  { metric: "procsNoApp", max: 0, note: "no app open: 0 browser processes" },
  { metric: "readyMs", max: 600, note: "ready to painted, warm" },
  { metric: "procs", max: 12, note: "processes, trivial page" },
  { metric: "pssMb", max: 500, note: "PSS, trivial page" },
  { metric: "idleCpuPct", max: 0.5, note: "idle CPU of the tree" },
];

export interface Row {
  metric: string;
  value: number;
  max: number;
  pass: boolean;
  note: string;
}

export const evaluate = (report: Report, budgets: readonly Budget[] = BUDGETS): Row[] =>
  budgets.map(({ metric, max, note }) => ({ metric, value: report[metric], max, pass: report[metric] <= max, note }));

/** utime + stime in clock ticks from the text of /proc/<pid>/stat; the command name may hold spaces and parentheses. */
export function cpuTicks(stat: string): number {
  const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");

  return Number(fields[11]) + Number(fields[12]);
}

/** Percent of one core used over `ms` milliseconds, from a tick delta at `hz` ticks a second. */
export const cpuPercent = (ticks: number, ms: number, hz = 100): number => (ticks / hz / (ms / 1000)) * 100;

/** The `Pss:` line of /proc/<pid>/smaps_rollup in megabytes; 0 when it is missing. */
export function pssMb(rollup: string): number {
  const match = /^Pss:\s+(\d+) kB/m.exec(rollup);

  return match ? Number(match[1]) / 1024 : 0;
}

/** The pids whose command line names the profile directory: the whole tree of one browser. */
export const treeOf = (cmdlines: ReadonlyMap<number, string>, profile: string): number[] =>
  [...cmdlines].flatMap(([pid, cmdline]) => (`${cmdline} `.includes(`--user-data-dir=${profile} `) ? [pid] : []));

export function renderTable(rows: readonly Row[]): string {
  const lines = ["| metric | value | budget | result | note |", "| --- | ---: | ---: | --- | --- |"];

  for (const row of rows) lines.push(`| ${row.metric} | ${Math.round(row.value * 100) / 100} | ${row.max} | ${row.pass ? "pass" : "FAIL"} | ${row.note} |`);

  return lines.join("\n");
}
