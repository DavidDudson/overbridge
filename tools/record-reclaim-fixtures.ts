/**
 * Records the TypeScript reclaimer's decisions (`src/reclaim.ts`, `src/pressure.ts`) as golden fixtures for the Rust port
 * (`crates/obd/src/reclaim.rs`, `pressure.rs`): which program a label runs, the heavy roots of a tree, the per-workspace streaks,
 * how the machine reads, the victims, and every rung of the ladder with its state, plus the messages the agent is told.
 * Run: `bun tools/record-reclaim-fixtures.ts`. The Rust tests read `proto/fixtures/reclaim/cases.json`;
 * `test/reclaim-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { MachineSample } from "../src/machine-load";
import { assess, deprioritiseTargets, describeAction, machineLine, planPressure, pressureMessage, rankVictims, victimsOf, type Candidates, type PressureAction, type PressureInput } from "../src/pressure";
import { emptyPressureState, type PressureState } from "../src/pressure-state";
import { GroupKind, type ProcNode, type UsageGroup } from "../src/proc-usage";
import type { MachineConfig, ReclaimConfig } from "../src/project-config";
import { emptyReclaimState, heavyRoots, planReclaim, programOf, reclaimMessage, type ReclaimState } from "../src/reclaim";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/reclaim/cases.json");

const node = (pid: number, label: string, o: { comm?: string; cpu?: number; rss?: number; age?: number } = {}, children: ProcNode[] = []): ProcNode => ({ pid, comm: o.comm ?? label.split(" ")[0]!.split("/").pop()!, label, cpuPercent: o.cpu ?? 0, rssKb: o.rss ?? 1_000, elapsedSeconds: o.age ?? 60, children });

const total = (n: ProcNode): ProcNode[] => [n, ...n.children.flatMap(total)];

const group = (name: string, kind: UsageGroup["kind"], roots: ProcNode[]): UsageGroup => {
  const all = roots.flatMap(total);

  return { name, kind, cpuPercent: all.reduce((a, p) => a + p.cpuPercent, 0), rssKb: all.reduce((a, p) => a + p.rssKb, 0), procs: all.length, roots, subagents: [] };
};

// SAFETY: the literal lists every field of MachineConfig, only widened to satisfy the optional keys
const MACHINE_CONFIG: MachineConfig = { enabled: true, dryRun: false, cpuLimit: 90, memoryPercent: 92, memoryCritical: 97, swapRate: 500, psiMemory: 25, psiCpu: 0, samples: 3, clearSamples: 4, cooldownSeconds: 60, sleepMaxSeconds: 600, pause: true, pauseDieSeconds: 3600, minShare: 3, protect: [] } as MachineConfig;

// SAFETY: the literal lists every field of ReclaimConfig
const CONFIG: ReclaimConfig = { enabled: true, cpuPercent: 80, memoryPercent: 80, samples: 3, graceSeconds: 5, machine: MACHINE_CONFIG } as ReclaimConfig;

const MACHINE = { cores: 4, memKb: 16_000_000 };

const checkTree = (base: number, o: { cpu?: number; rss?: number; age?: number } = {}) =>
  node(base, "overbridge check app -- nx test", { comm: "overbridge" }, [
    node(base + 1, "node /w/node_modules/.bin/nx.js run app:test", { comm: "node", cpu: o.cpu ?? 100, rss: o.rss ?? 800_000, age: o.age ?? 120 }, [
      node(base + 2, "jest --ci", { comm: "jest", cpu: o.cpu ?? 100, rss: o.rss ?? 800_000, age: o.age ?? 120 }),
      node(base + 3, "node worker.js", { comm: "node", cpu: 50, rss: 300_000, age: o.age ?? 120 }),
    ]),
  ]);

const agent = (base: number, children: ProcNode[]) => node(base, "claude --resume", { comm: "claude", cpu: 5, rss: 500_000 }, children);

const shellTree = (base: number) => node(base, "bash -lc build", { comm: "bash" }, [node(base + 1, "python train.py --epochs 3", { comm: "python", cpu: 160, rss: 4_000_000, age: 30 })]);

const groups = (): UsageGroup[] => [
  group("top", GroupKind.Workspace, [agent(100, [checkTree(110)])]),
  group("mid", GroupKind.Workspace, [agent(200, [checkTree(210, { cpu: 80, rss: 600_000 })]), node(230, "pnpm run perf-test", { comm: "pnpm", cpu: 70, rss: 200_000 })]),
  group("low", GroupKind.Workspace, [agent(300, [shellTree(310)]), agent(320, [node(330, "tsc -b", { comm: "tsc", cpu: 90, rss: 900_000, age: 10 })])]),
  group("tiny", GroupKind.Workspace, [agent(400, [node(410, "sleep 100", { comm: "sleep", cpu: 0.1, rss: 100 })])]),
  group("orch", GroupKind.Orchestration, [agent(500, [checkTree(510)])]),
];

const programs = () => ["node nx.js run test", "/usr/bin/node /w/node_modules/.bin/vitest.mjs --run", "bun test src", "bun run build", "bun --watch x.ts", "node --inspect server.cjs", "node", "  ", "", "/opt/tsc -b", "claude --x", "ngcc", "deno run a.ts", "nodejs vite.mts", "overbridge check x", "python3 a.py", "./node_modules/.bin/jest"].map((label) => ({ label, program: programOf(label) ?? null }));

const reclaimCases = () => {
  const gs = groups();
  const hot = (g: UsageGroup[]) => g.map((x) => (x.name === "mid" ? { ...x, cpuPercent: 4 * 90 } : x));

  const mk = (name: string, input: { groups: UsageGroup[]; machine?: typeof MACHINE; cpuMeasured?: boolean; config?: ReclaimConfig; state?: ReclaimState; now: number }) => {
    const full = { groups: input.groups, machine: input.machine ?? MACHINE, cpuMeasured: input.cpuMeasured ?? true, config: input.config ?? CONFIG, state: input.state ?? emptyReclaimState(), now: input.now };

    return { name, input: full, plan: planReclaim(full) };
  };

  const out: ReturnType<typeof mk>[] = [];
  let state = emptyReclaimState();

  for (const now of [100_000, 120_000, 140_000, 160_000]) {
    const c = mk("streak at " + now, { groups: hot(gs), state, now });
    out.push(c);
    state = c.plan.state;
  }

  const seen = { at: 100_000, streaks: { mid: { cpu: 2, mem: 0 }, low: { cpu: 0, mem: 2 } } };
  out.push(mk("too close to the last pass keeps the state", { groups: hot(gs), state: seen, now: 105_000 }));
  out.push(mk("a long gap forgets the streaks", { groups: hot(gs), state: seen, now: 400_000 }));
  out.push(mk("cpu is not counted without a baseline", { groups: hot(gs), state: seen, now: 120_000, cpuMeasured: false }));
  out.push(mk("memory over the limit reaches the memory reason", { groups: gs.map((x) => (x.name === "low" ? { ...x, rssKb: 14_000_000 } : x)), state: { at: 100_000, streaks: { low: { cpu: 0, mem: 2 } } }, now: 120_000 }));
  out.push(mk("hot but nothing heavy keeps counting", { groups: gs.map((x) => (x.name === "tiny" ? { ...x, cpuPercent: 4 * 99 } : x)), state: { at: 100_000, streaks: { tiny: { cpu: 5, mem: 0 } } }, now: 120_000 }));
  out.push(mk("an unknown machine memory counts only cpu", { groups: hot(gs), machine: { cores: 0, memKb: 0 }, state: seen, now: 120_000 }));
  out.push(mk("both over: cpu wins", { groups: gs.map((x) => (x.name === "mid" ? { ...x, cpuPercent: 400, rssKb: 15_000_000 } : x)), state: { at: 100_000, streaks: { mid: { cpu: 2, mem: 2 } } }, now: 120_000 }));

  return out;
};

const heavyCases = () => groups().map((g) => ({ group: g, roots: heavyRoots(g) }));

// SAFETY: the literal lists every field of MachineSample
const SAMPLE: MachineSample = { at: 1_000_000, cpuPercent: 40, memUsedPercent: 50, memAvailKb: 8_000_000, memTotalKb: 16_000_000, swapUsedPercent: 0, swapRate: 0, psi: { cpu: 0, memory: 0, memoryFull: 0, io: 0 } } as MachineSample;

const samples = (): MachineSample[] => [
  SAMPLE,
  { ...SAMPLE, cpuPercent: 95 },
  { ...SAMPLE, cpuPercent: 90 },
  { ...SAMPLE, cpuPercent: undefined },
  { ...SAMPLE, cpuPercent: 72, memUsedPercent: 86.9 },
  { ...SAMPLE, memUsedPercent: 92 },
  { ...SAMPLE, memUsedPercent: 97.4, swapUsedPercent: 60 },
  { ...SAMPLE, memUsedPercent: 85, swapRate: 800, swapUsedPercent: 30 },
  { ...SAMPLE, memUsedPercent: 70, swapRate: 800 },
  { ...SAMPLE, swapRate: undefined, psi: undefined },
  { ...SAMPLE, psi: { cpu: 40, memory: 30, memoryFull: 12, io: 3 }, memUsedPercent: 93 },
  { ...SAMPLE, psi: { cpu: 40, memory: 30, memoryFull: 12, io: 3 }, memUsedPercent: 60 },
  { ...SAMPLE, psi: { cpu: 5, memory: 13, memoryFull: 0, io: 0 }, memUsedPercent: 86.9 },
];

const assessCases = () =>
  [MACHINE_CONFIG, { ...MACHINE_CONFIG, psiCpu: 30 }, { ...MACHINE_CONFIG, psiMemory: 0, swapRate: 100 }].flatMap((config) => samples().map((sample) => ({ config, sample, assessment: assess(sample, config), line: machineLine(sample) })));

interface Classes {
  ranks: Record<string, number>;
  fallback: number;
  count: number;
}

const CLASSES: Classes = { ranks: { top: 0, mid: 1, low: 2, tiny: 2 }, fallback: 1, count: 3 };

const candidates = (gs: UsageGroup[], classes: Classes, config: MachineConfig, machine = MACHINE): Candidates => ({ groups: gs, machine, classRank: (ws) => classes.ranks[ws] ?? classes.fallback, classCount: classes.count, config });

const victimCases = () => {
  const out = [];

  // SAFETY: each tuple pairs a Classes value with a MachineConfig, as the literals show
  for (const [classes, config] of [[CLASSES, MACHINE_CONFIG], [{ ...CLASSES, count: 1 }, MACHINE_CONFIG], [CLASSES, { ...MACHINE_CONFIG, protect: ["low", "perf-test", "python"] }], [CLASSES, { ...MACHINE_CONFIG, minShare: 40 }]] as [Classes, MachineConfig][]) {
    const c = candidates(groups(), classes, config);
    const perGroup = c.groups.map((g) => ({ ws: g.name, victims: victimsOf(g, MACHINE, config.minShare) }));
    const all = perGroup.flatMap((p) => p.victims);
    out.push({ classes, config, groups: c.groups, perGroup, ranked: { cpu: rankVictims(all, c, false), memory: rankVictims(all, c, true) }, deprioritise: { none: deprioritiseTargets(c, [], false), after: deprioritiseTargets(c, ["mid"], false) } });
  }

  return out;
};

interface PressureCase {
  name: string;
  input: { groups: UsageGroup[]; machine: typeof MACHINE; classes: Classes; config: MachineConfig; pausable: string[] | null; idle: string[] | null; sample: MachineSample; state: PressureState; now: number };
  plan?: unknown;
}

const NOW = 5_000_000;
const hotState = (over: Partial<PressureState> = {}): PressureState => ({ ...emptyPressureState(), hot: 3, clear: 0, actedAt: NOW - 120_000, ...over });

const runPressure = (c: PressureCase): PressureCase => {
  const i = c.input;
  const input: PressureInput = { ...candidates(i.groups, i.classes, i.config, i.machine), pausable: i.pausable ? (ws) => i.pausable!.includes(ws) : undefined, idle: i.idle ? (ws) => i.idle!.includes(ws) : undefined, sample: i.sample, state: structuredClone(i.state), now: i.now };
  const plan = planPressure(input);

  return { ...c, plan: { state: plan.state, actions: plan.actions, assessment: plan.assessment } };
};

const pressureCases = (): PressureCase[] => {
  const gs = groups();
  const base = { groups: gs, machine: MACHINE, classes: CLASSES, config: MACHINE_CONFIG, pausable: null, idle: null, sample: { ...SAMPLE, cpuPercent: 95 }, state: hotState(), now: NOW };
  const memHot = { ...SAMPLE, cpuPercent: 30, memUsedPercent: 94 };
  const critical = { ...SAMPLE, cpuPercent: 30, memUsedPercent: 98 };
  const calm = { ...SAMPLE, cpuPercent: 20, memUsedPercent: 50 };
  const sleeper = (ws: string, pids: number[], since: number) => ({ ws, pids, label: "jest --ci", since });

  const cases: PressureCase[] = [
    { name: "first hot pass only counts", input: { ...base, state: hotState({ hot: 0 }) } },
    { name: "cooldown not over", input: { ...base, state: hotState({ actedAt: NOW - 10_000 }) } },
    { name: "ready on cpu deprioritises up to three workspaces", input: base },
    { name: "already niced goes to a stop", input: { ...base, state: hotState({ deprioritised: ["mid", "low", "tiny"], level: 1 }) } },
    { name: "memory hot skips renice and stops the biggest", input: { ...base, sample: memHot } },
    { name: "critical memory kills", input: { ...base, sample: critical } },
    { name: "kill of something already asleep", input: { ...base, sample: memHot, state: hotState({ deprioritised: ["mid", "low"], asleep: [sleeper("low", [312, 311, 310], NOW - 60_000), sleeper("mid", [211, 212, 213, 210], NOW - 30_000)] }) } },
    { name: "cpu hot only stops what still runs", input: { ...base, state: hotState({ deprioritised: ["mid", "low"], asleep: [sleeper("mid", [211, 212, 213, 210], NOW - 30_000)] }) } },
    { name: "an idle agent is paused first", input: { ...base, pausable: ["mid", "low", "tiny"], idle: ["tiny", "mid"], state: hotState({ deprioritised: ["mid", "low", "tiny"] }) } },
    { name: "a busy workspace is paused when none is idle", input: { ...base, pausable: ["mid", "low"], idle: [], state: hotState({ deprioritised: ["mid", "low", "tiny"] }) } },
    { name: "a failed pause moves on to a stop", input: { ...base, pausable: ["mid", "low"], idle: [], state: hotState({ deprioritised: ["mid", "low", "tiny"], pauseFailed: ["mid", "low", "tiny"] }) } },
    { name: "pause off in config", input: { ...base, config: { ...MACHINE_CONFIG, pause: false }, pausable: ["mid", "low"], idle: ["tiny"], state: hotState({ deprioritised: ["mid", "low", "tiny"] }) } },
    { name: "a sleeper past its cap is resumed even when hot", input: { ...base, state: hotState({ hot: 1, asleep: [sleeper("low", [312, 311], NOW - 700_000), sleeper("mid", [211], NOW - 10_000)] }) } },
    { name: "calm long enough resumes the oldest sleeper", input: { ...base, sample: calm, state: { ...emptyPressureState(), clear: 4, level: 2, asleep: [sleeper("mid", [211], NOW - 30_000), sleeper("low", [312], NOW - 90_000)] } } },
    { name: "calm resumes a paused workspace after the sleepers", input: { ...base, sample: calm, state: { ...emptyPressureState(), clear: 4, level: 2, paused: [{ ws: "low", since: NOW - 50_000 }, { ws: "mid", since: NOW - 90_000, idle: true }] } } },
    { name: "calm with nothing held resets the episode", input: { ...base, sample: calm, state: { ...emptyPressureState(), clear: 4, level: 3, deprioritised: ["mid"], pauseFailed: ["low"] } } },
    { name: "calm but not long enough", input: { ...base, sample: calm, state: { ...emptyPressureState(), clear: 2, level: 3, deprioritised: ["mid"] } } },
    { name: "an idle pause past its limit is removed and a busy one capped", input: { ...base, sample: calm, state: { ...emptyPressureState(), paused: [{ ws: "mid", since: NOW - 4_000_000, idle: true }, { ws: "low", since: NOW - 700_000 }, { ws: "tiny", since: NOW - 1_000 }] } } },
    { name: "protected workspaces and programs are never victims", input: { ...base, config: { ...MACHINE_CONFIG, protect: ["low", "jest"] }, state: hotState({ deprioritised: ["mid"] }) } },
    { name: "a single class protects nobody", input: { ...base, classes: { ...CLASSES, count: 1 }, state: hotState({ deprioritised: [] }) } },
    { name: "psi cpu makes it hot with the cpu quiet", input: { ...base, config: { ...MACHINE_CONFIG, psiCpu: 30 }, sample: { ...SAMPLE, cpuPercent: 50, psi: { cpu: 31, memory: 0, memoryFull: 0, io: 0 } } } },
    { name: "swapping with memory high is memory pressure", input: { ...base, sample: { ...SAMPLE, cpuPercent: 30, memUsedPercent: 85, swapRate: 900 } } },
    { name: "a first sample has no cpu to count", input: { ...base, sample: { ...SAMPLE, cpuPercent: undefined, swapRate: undefined, memUsedPercent: 93 } } },
  ];

  return cases.map(runPressure);
};

const messageCases = () => {
  const gs = groups();
  const c = candidates(gs, CLASSES, MACHINE_CONFIG);
  const all = gs.filter((g) => g.kind === GroupKind.Workspace).flatMap((g) => victimsOf(g, MACHINE, 3));
  const victims = rankVictims(all, c, false);
  const note = { machine: machineLine({ ...SAMPLE, cpuPercent: 95, swapUsedPercent: 12 }), reasons: ["CPU 95% of all cores (limit 90%)", "memory 93% used (limit 92%)"], sleepMaxSeconds: 600 };
  const odd = { ...victims[0]!, label: "echo `rm -rf /`\x07 \x1b[31mred\x1b[0m   spaced  " + "x".repeat(200), rerun: "overbridge check app -- `evil`" };
  const idle = { ws: "tiny", pid: 0, label: "idle agent", kind: "idle" as const, pids: [], stopPids: [], cpuShare: 0, memShare: 3.2, elapsedSeconds: 0 };

  const actions: PressureAction[] = [
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    ...["deprioritise", "pause", "sleep"].flatMap((type) => victims.slice(0, 3).map((victim) => ({ type, victim }) as PressureAction)),
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    ...victims.slice(0, 3).map((victim) => ({ type: "kill", victim, wasAsleep: false }) as PressureAction),
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    { type: "sleep", victim: odd } as PressureAction,
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    { type: "kill", victim: odd, wasAsleep: true } as PressureAction,
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    { type: "pause", victim: idle } as PressureAction,
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    { type: "resume", sleeper: { ws: "low", pids: [1, 2], label: "jest --ci", since: 1 }, why: "calm" } as PressureAction,
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    { type: "unpause", paused: { ws: "low", since: 1 }, why: "expired" } as PressureAction,
    // SAFETY: each literal carries exactly the fields of its PressureAction variant
    { type: "remove", paused: { ws: "low", since: 1, idle: true } } as PressureAction,
  ];

  return {
    note,
    // SAFETY: a "victim" key narrows the action to the variants that carry one
    actions: actions.map((action) => ({ action, line: describeAction(action), message: "victim" in action ? pressureMessage(action as Extract<PressureAction, { victim: unknown }>, note) : null })),
    reclaim: groups().map((g) => ({ ws: g.name, roots: heavyRoots(g) })).filter((h) => h.roots.length).flatMap((h) => (["cpu", "memory"] as const).map((reason) => {
      const hog = { ws: h.ws, reason, cpuPercent: 183.4, memPercent: 41.5, roots: h.roots };

      return { hog, samples: 3, passSeconds: 20, message: reclaimMessage(hog, 3, 20) };
    })),
  };
};

export async function record() {
  return { program: programs(), heavy: heavyCases(), reclaim: reclaimCases(), assess: assessCases(), victims: victimCases(), pressure: pressureCases(), messages: messageCases() };
}

if (import.meta.main) {
  writeFileSync(FIXTURE, JSON.stringify(await record(), null, 1) + "\n");
}
