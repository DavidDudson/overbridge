/**
 * `just gui-bench`: startup, idle CPU and resident memory of the `ob-gui` window, the head build against a base build
 * run in alternation (see tools/gui-bench-lib.ts for the gate). Linux only (it reads /proc). The window needs a display.
 *
 *   bun tools/gui-bench.ts --head target/release/ob-gui [--base path/to/base/ob-gui] [--runs 10] [--idle-seconds 60]
 *
 * With --base a regression exits 1. Without it the head is measured and printed, nothing is compared.
 */
import { readFileSync } from "node:fs";
import { alternate, compare, cpuPercent, parseFirstFrame, parseRenderStats, percentile, renderVerdicts, withinCeiling, type Allowance, type Verdict } from "./gui-bench-lib";

const flag = (name: string, fallback: string) => {
  const at = Bun.argv.indexOf(`--${name}`);

  return at === -1 ? fallback : (Bun.argv[at + 1] ?? fallback);
};

const HEAD = flag("head", "target/release/ob-gui");
const BASE = flag("base", "");
const RUNS = Number(flag("runs", "10"));
const IDLE_SECONDS = Number(flag("idle-seconds", "60"));
/** The window settles for this long before its idle hold (SETTLE in crates/ob-gui/src/shell.rs). */
const SETTLE_MS = 3000;
const START_TIMEOUT_MS = 30_000;
const TICKS_PER_SECOND = 100;
/** Renders a window may do over the idle hold, whatever the base did: a window at rest redraws about never. */
const IDLE_RENDER_CEILING = 30;
/** How much worse than the base each metric may get: a share of the base, never below the unit floor. */
const ALLOWANCE: Record<"firstFrame" | "idleCpu" | "rss" | "renderP95" | "idleRenders", Allowance> = {
  renderP95: { relative: 0.5, floor: 500 },
  idleRenders: { relative: 0, floor: 2 },
  firstFrame: { relative: 0.15, floor: 40 },
  idleCpu: { relative: 0.5, floor: 0.3 },
  rss: { relative: 0.1, floor: 10_000 },
};

type ArmName = "base" | "head";

type Arm = { name: ArmName; bin: string };

async function firstFrame(bin: string): Promise<number> {
  const proc = Bun.spawn({ cmd: [bin], env: { ...Bun.env, OB_GUI_BENCH: "1", OB_GUI_EXIT: "1" }, stdout: "ignore", stderr: "pipe", timeout: START_TIMEOUT_MS });
  const [text, code] = await Promise.all([new Response(proc.stderr).text(), proc.exited]);
  const ms = parseFirstFrame(text);

  if (code !== 0 || ms === undefined) throw new Error(`${bin} exited ${code} without a first frame: ${text.slice(-300)}`);

  return ms;
}

const ticksOf = (pid: number): number => {
  const fields = readFileSync(`/proc/${pid}/stat`, "utf8").split(") ")[1]?.split(" ") ?? [];

  return Number(fields[11]) + Number(fields[12]);
};

const rssKbOf = (pid: number): number => Number(/^VmRSS:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/status`, "utf8"))?.[1] ?? 0);

/** Idle CPU (percent of one core), resident memory (kB), renders and render time of a window held open for `IDLE_SECONDS`. */
async function idle(bin: string): Promise<{ cpu: number; rss: number; renders: number; renderP95: number }> {
  const proc = Bun.spawn({ cmd: [bin], env: { ...Bun.env, OB_GUI_IDLE_SECONDS: String(IDLE_SECONDS) }, stdout: "ignore", stderr: "pipe", timeout: SETTLE_MS + (IDLE_SECONDS + 30) * 1000 });
  const stderr = new Response(proc.stderr).text();

  await Bun.sleep(SETTLE_MS);
  const before = ticksOf(proc.pid);

  await Bun.sleep(IDLE_SECONDS * 1000);
  const cpu = cpuPercent(before, ticksOf(proc.pid), TICKS_PER_SECOND, IDLE_SECONDS);
  const rss = rssKbOf(proc.pid);
  const [text, code] = await Promise.all([stderr, proc.exited]);
  const stats = parseRenderStats(text);

  if (code !== 0 || stats === undefined) throw new Error(`${bin} exited ${code} without its render counts: ${text.slice(-300)}`);

  return { cpu, rss, renders: stats.idleRenders, renderP95: stats.renderP95Us };
}

const headArm: Arm = { name: "head", bin: HEAD };
const baseArm: Arm = { name: "base", bin: BASE };
const arms: Arm[] = BASE ? [baseArm, headArm] : [headArm];
const order: Arm[] = BASE ? alternate(RUNS, baseArm, headArm) : Array.from({ length: RUNS }, () => headArm);
const frames: Record<ArmName, number[]> = { base: [], head: [] };

await firstFrame(HEAD); // a cold start the later runs would otherwise carry (file cache, shader cache)

for (const arm of order) frames[arm.name].push(await firstFrame(arm.bin));

const emptyIdle = () => ({ cpu: [] as number[], rss: [] as number[], renders: [] as number[], renderP95: [] as number[] });
const idles: Record<ArmName, ReturnType<typeof emptyIdle>> = { base: emptyIdle(), head: emptyIdle() };

for (const arm of arms) {
  const sample = await idle(arm.bin);

  idles[arm.name].cpu.push(sample.cpu);
  idles[arm.name].rss.push(sample.rss);
  idles[arm.name].renders.push(sample.renders);
  idles[arm.name].renderP95.push(sample.renderP95);
}

const head = { firstFrameP50: percentile(frames.head, 50), firstFrameP95: percentile(frames.head, 95), idleCpuPercent: idles.head.cpu[0], rssKb: idles.head.rss[0], idleRenders: idles.head.renders[0], renderP95Us: idles.head.renderP95[0] };
const ceiling = withinCeiling("idle renders max", idles.head.renders[0] ?? 0, IDLE_RENDER_CEILING);

console.log(JSON.stringify({ runs: RUNS, idleSeconds: IDLE_SECONDS, head }));

if (!BASE) {
  console.log(renderVerdicts([ceiling]));
  process.exit(ceiling.regressed ? 1 : 0);
}

if (BASE) {
  const verdicts: Verdict[] = [
    compare("first frame ms", frames.base, frames.head, ALLOWANCE.firstFrame),
    compare("idle cpu %", idles.base.cpu, idles.head.cpu, ALLOWANCE.idleCpu),
    compare("rss kB", idles.base.rss, idles.head.rss, ALLOWANCE.rss),
    compare("idle renders", idles.base.renders, idles.head.renders, ALLOWANCE.idleRenders),
    compare("render p95 us", idles.base.renderP95, idles.head.renderP95, ALLOWANCE.renderP95),
    ceiling,
  ];

  console.log(renderVerdicts(verdicts));
  process.exit(verdicts.some((v) => v.regressed) ? 1 : 0);
}
