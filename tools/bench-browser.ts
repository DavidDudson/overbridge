/**
 * `just browser-bench`: start the Chromium the browser panel would start (`--app`, a managed profile), against a tiny local
 * page, and report ready time, process count, PSS and idle CPU as JSON, then the budget table.
 *
 * Options: --headless (no display needed), --idle-seconds 10, --table, --check (exit 1 when a budget fails).
 * The page is served by this script, the profile is a temp dir that is removed, and the bench alone opens the debugging
 * port (`--remote-debugging-port=0`) to learn when the page has loaded; the panel itself opens none.
 */
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { BUDGETS, cpuPercent, cpuTicks, evaluate, pssMb, renderTable, treeOf, type Report } from "./bench-browser-lib";

const args = process.argv.slice(2);
const flag = (name: string): boolean => args.includes(name);

const option = (name: string, fallback: number): number => {
  const at = args.indexOf(name);

  return at >= 0 ? Number(args[at + 1]) : fallback;
};

const headless = flag("--headless");
const idleSeconds = option("--idle-seconds", 10);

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

const ticksOf = (pids: number[]): number => sum(pids, (pid) => cpuTicks(readFileSync(`/proc/${pid}/stat`, "utf8")));
const sleep = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));

const server = Bun.serve({ port: 0, fetch: () => new Response("<title>bench</title><body style='margin:0;background:#123'>idle</body>", { headers: { "content-type": "text/html" } }) });
const url = `http://127.0.0.1:${server.port}/`;
const profile = mkdtempSync(join(tmpdir(), "ob-browser-bench-"));

const procsNoApp = treeOf(cmdlines(), profile).length;
const started = performance.now();

const child = Bun.spawn(
  ["chromium", `--app=${url}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--class=overbridge-browser-bench", "--remote-debugging-port=0", ...(headless ? ["--headless=new"] : [])],
  { env: { ...process.env, TMPDIR: "/tmp" }, stdout: "ignore", stderr: "ignore" },
);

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

    await sleep(25);
  }

  throw new Error("the page never loaded");
}

try {
  const ready = await readyMs();
  await sleep(2000);
  const pids = treeOf(cmdlines(), profile);
  const before = ticksOf(pids);
  await sleep(idleSeconds * 1000);
  const after = ticksOf(treeOf(cmdlines(), profile));
  const version = await Bun.spawn(["chromium", "--version"], { stdout: "pipe" }).stdout.text();

  const report: Report = {
    mode: headless ? "headless" : "headed",
    chromium: version.trim(),
    procsNoApp,
    readyMs: Math.round(ready),
    procs: pids.length,
    pssMb: Math.round(sum(pids, (pid) => pssMb(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8")))),
    idleCpuPct: Math.round(cpuPercent(after - before, idleSeconds * 1000) * 100) / 100,
  };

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

  child.kill();
  server.stop(true);
  rmSync(profile, { recursive: true, force: true });
}
