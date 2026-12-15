/**
 * Cost of one reclaim pass's decisions and state files in the TypeScript code: `planReclaim` and `planPressure` over the recorded five-group snapshot,
 * then `reclaim.json` and `pressure.json` written (temp file and rename, as `src/reclaim-run.ts` does), and the process's resident memory. The twin of
 * `crates/obd/examples/reclaim_bench.rs`. Run: `bun tools/bench-reclaim.ts`.
 */
import { mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { planPressure } from "../src/pressure";
import { emptyPressureState, type PressureState } from "../src/pressure-state";
import { emptyReclaimState, planReclaim, type ReclaimState } from "../src/reclaim";

const WARMUP = 200;
const COUNT = 2000;
const rssKib = () => Number(/VmRSS:\s+(\d+)/.exec(readFileSync("/proc/self/status", "utf8"))?.[1] ?? 0);

const fixture = JSON.parse(readFileSync(join(import.meta.dir, "../proto/fixtures/reclaim/cases.json"), "utf8"));
const input = fixture.reclaim[0].input;
const sample = fixture.pressure[2].input.sample;
const machine = { cores: 4, memKb: 16_000_000 };
const rank = (ws: string) => (ws === "top" ? 0 : ws === "mid" ? 1 : 2);
const dir = mkdtempSync(join(tmpdir(), "reclaim-bench-"));

const put = (name: string, value: ReclaimState | PressureState) => {
  const file = join(dir, name);
  const tmp = `${file}.${process.pid}.tmp`;

  writeFileSync(tmp, JSON.stringify(value));
  renameSync(tmp, file);
};

const before = rssKib();
let reclaimState = emptyReclaimState();
let pressureState: PressureState = { ...emptyPressureState(), hot: 3 };
const times: number[] = [];

for (let i = 0; i < WARMUP + COUNT; i++) {
  const t = performance.now();
  const now = 5_000_000 + i * 20_000;
  const plan = planReclaim({ groups: input.groups, machine, cpuMeasured: true, config: input.config, state: reclaimState, now });
  const ladder = planPressure({ groups: input.groups, machine, classRank: rank, classCount: 3, config: input.config.machine, sample, state: pressureState, now });

  put("reclaim.json", plan.state);
  put("pressure.json", ladder.state);
  reclaimState = plan.state;
  pressureState = { ...emptyPressureState(), hot: 3 };

  if (i >= WARMUP) times.push((performance.now() - t) * 1000);
}

times.sort((a, b) => a - b);

const pick = (p: number) => times[Math.floor(times.length * p) - 1]!;

console.log(`reclaim pass decisions + state files: p50 ${pick(0.5).toFixed(0)} us, p95 ${pick(0.95).toFixed(0)} us, max ${times[times.length - 1]!.toFixed(0)} us over ${COUNT}; rss ${rssKib()} KiB (+${rssKib() - before} KiB)`);

rmSync(dir, { recursive: true, force: true });
