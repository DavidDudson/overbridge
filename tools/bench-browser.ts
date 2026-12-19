/** Start the browser panel's Chromium over a local page and report ready time, processes, PSS and idle CPU against the budgets. */
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { BUDGETS, cpuPercent, cpuTicks, evaluate, pssMb, renderTable, treeOf, type Report } from "./bench-browser-lib";

/** The browser to measure: the one `overbridge browser open` would start. */
const browserBin = process.env.OVERBRIDGE_BROWSER_BIN ?? "chromium";

const args = process.argv.slice(2);
const flag = (name: string): boolean => args.includes(name);

const option = (name: string, fallback: number): number => {
  const at = args.indexOf(name);

  return at >= 0 ? Number(args[at + 1]) : fallback;
};

const headless = flag("--headless");
const idleSeconds = option("--idle-seconds", 10);
const swapMs = args.includes("--swap-ms") ? option("--swap-ms", Number.NaN) : undefined;
const hiddenIdleCpuPct = args.includes("--hidden-cpu") ? option("--hidden-cpu", Number.NaN) : undefined;

if (!Number.isFinite(idleSeconds) || idleSeconds <= 0) throw new Error("--idle-seconds must be a positive number");

for (const [name, value] of [["--swap-ms", swapMs], ["--hidden-cpu", hiddenIdleCpuPct]] as const)
  if (value !== undefined && !(Number.isFinite(value) && value >= 0)) throw new Error(`${name} must be a non-negative number`);

const cmdlines = (): Map<number, string> => {
  const map = new Map<number, string>();

  for (const entry of readdirSync("/proc")) {
    if (!/^\d+$/.test(entry)) continue;

    try {
      map.set(Number(entry), readFileSync(`/proc/${entry}/cmdline`, "utf8").replaceAll("\0", " "));
    } catch {
      // the process ended between the listing and the read
    }
  }

  return map;
};

const sum = (pids: number[], read: (pid: number) => number): number =>
  pids.reduce((total, pid) => {
    try {
      return total + read(pid);
    } catch {
      return total;
    }
  }, 0);

const ticksOf = (pid: number): number => cpuTicks(readFileSync(`/proc/${pid}/stat`, "utf8"));
const server = Bun.serve({ port: 0, fetch: () => new Response("<title>bench</title><body style='margin:0;background:#123'>idle</body>", { headers: { "content-type": "text/html" } }) });
const url = `http://127.0.0.1:${server.port}/`;
const profile = mkdtempSync(join("/tmp", "ob-browser-bench-"));

const procsNoApp = [...cmdlines().values()].filter((cmdline) => cmdline.includes("--class=overbridge-browser")).length;
let child: { kill: () => void } | undefined;
const started = performance.now();

async function readyMs(): Promise<number> {
  for (let attempt = 0; attempt < 400; attempt++) {
    try {
      const port = readFileSync(join(profile, "DevToolsActivePort"), "utf8").split("\n")[0];
      // SAFETY: /json/list answers an array of targets, each with a type and a title; anything else fails the `some` below.
      const targets = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as { type: string; title: string }[];

      if (targets.some((target) => target.type === "page" && target.title === "bench")) return performance.now() - started;
    } catch {
      // not up yet
    }

    await Bun.sleep(25);
  }

  throw new Error("the page never loaded");
}

try {
  child = Bun.spawn(
    [browserBin, `--app=${url}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--class=overbridge-browser-bench", "--remote-debugging-port=0", ...(headless ? ["--headless=new"] : [])],
    { env: { ...process.env, TMPDIR: "/tmp" }, stdout: "ignore", stderr: "ignore" },
  );
  const ready = await readyMs();
  await Bun.sleep(2000);
  const pids = treeOf(cmdlines(), profile);
  const before = new Map(pids.map((pid) => [pid, ticksOf(pid)]));
  await Bun.sleep(idleSeconds * 1000);
  const afterPids = treeOf(cmdlines(), profile);

  if (afterPids.length < pids.length) throw new Error(`the browser lost ${pids.length - afterPids.length} processes during the idle window`);

  const ticks = sum(afterPids, (pid) => ticksOf(pid) - (before.get(pid) ?? 0));
  const version = await Bun.spawn([browserBin, "--version"], { stdout: "pipe" }).stdout.text();

  const report: Report = {
    mode: headless ? "headless" : "headed",
    chromium: version.trim(),
    procsNoApp,
    readyMs: Math.round(ready),
    procs: pids.length,
    pssMb: Math.round(sum(pids, (pid) => pssMb(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8")))),
    idleCpuPct: Math.round(cpuPercent(ticks, idleSeconds * 1000) * 100) / 100,
  };

  if (swapMs !== undefined) report.swapMs = swapMs;

  if (hiddenIdleCpuPct !== undefined) report.hiddenIdleCpuPct = hiddenIdleCpuPct;

  console.log(JSON.stringify(report));
  const rows = evaluate(report, BUDGETS);

  if (flag("--table") || flag("--check")) console.log(renderTable(rows));

  if (flag("--check") && rows.some((row) => !row.pass)) process.exitCode = 1;
} finally {
  for (const pid of treeOf(cmdlines(), profile)) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {
      // already gone
    }
  }

  child?.kill();
  server.stop(true);
  rmSync(profile, { recursive: true, force: true });
}
