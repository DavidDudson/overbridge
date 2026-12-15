/**
 * Records the TypeScript CPU priority pass (`src/cpu-priority.ts`, `src/cpu-priority-run.ts`, the class targets of
 * `src/check-priority.ts`) as golden fixtures for the Rust port (`crates/obd/src/priority.rs`): each class's nice, which
 * process belongs to which workspace, what a pass renices and moves in or out of Darwin background, and the commands a whole
 * pass runs. Run: `bun tools/record-priority-fixtures.ts`. The Rust tests read `proto/fixtures/priority/cases.json`;
 * `test/priority-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { classTarget, classTargets, type PriorityClass } from "../src/check-priority";
import { BackgroundPolicy, type PriorityReport, protectedPids, workspaceOf } from "../src/cpu-priority";
import { applyPriority, type ApplyDeps } from "../src/cpu-priority-run";
import type { EnvProc } from "../src/proc";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/priority/cases.json");

const p = (pid: number, ppid: number, comm: string, nice: number, env?: string): EnvProc => {
  const proc: EnvProc = { pid, ppid, comm, state: "S", nice };

  if (env !== undefined) proc.env = env;

  return proc;
};

// SAFETY: a PriorityClass needs an icon only for display; the pass never reads it
const cls = (c: Omit<PriorityClass, "icon">): PriorityClass => ({ icon: "*", ...c });

const CLASSES: PriorityClass[] = [cls({ name: "high" }), cls({ name: "normal", default: true }), cls({ name: "low", background: true })];

const CLASS_SETS = {
  defaults: CLASSES,
  "an explicit nice and no default flag": [cls({ name: "a", nice: 3 }), cls({ name: "b", nice: 12, background: true }), cls({ name: "c" })],
  "many classes clamp at 19": Array.from({ length: 7 }, (_, i) => cls({ name: `c${i}`, default: i === 4 })),
  "no classes": [],
  "a default beyond the first": [cls({ name: "x" }), cls({ name: "y", default: true })],
} satisfies Record<string, PriorityClass[]>;

const NAMES = ["high", "normal", "low", "nope", "", "c", "y"];

const classCases = () =>
  Object.entries(CLASS_SETS).map(([name, classes]) => ({ name, classes, targets: classTargets(classes), byName: NAMES.map((n) => ({ name: n, target: classTarget(classes, n) })) }));

/** tmux holds everything; `a` and `b` are workspaces, an app and a daemon sit below them. */
const PROCS: EnvProc[] = [
  p(1, 0, "init", 0),
  p(2, 1, "tmux", 0, ""),
  p(3, 2, "bash", 0, ""),
  p(10, 3, "claude", 0, "a"),
  p(11, 10, "node", 0, "a"),
  p(12, 11, "vite", 2, "a"),
  p(13, 11, "worker", 9, "a"),
  p(20, 3, "claude", 0, "b"),
  p(21, 20, "node", 5, "b"),
  p(22, 21, "nested", 5, "b-inner"),
  p(30, 1, "daemon", 0, "a"),
  p(40, 3, "claude", 7, "c"),
  p(50, 1, "server", 0, "a"),
  p(51, 50, "child", 0, "a"),
  p(60, 3, "tab", 0, ""),
  p(61, 60, "agent", 0, ""),
  p(70, 1, "noenv", 0),
  p(71, 70, "inherits", 0),
];

const protectedCases = () => [[], [50], [51], [999], [40, 71]].map((extra) => ({ extra, protected: [...protectedPids(PROCS, extra)].sort((a, b) => a - b) }));

const ownerCases = () =>
  [[], [50], [11]].map((extra) => {
    const owners = workspaceOf(PROCS, protectedPids(PROCS, extra));

    return { extra, owners: Object.fromEntries([...owners].map(([pid, ws]) => [String(pid), ws])) };
  });

const NICES = classTargets(CLASSES).map((t) => t.nice);

interface Run {
  name: string;
  enabled?: boolean;
  procs?: EnvProc[] | null;
  classes: [string, string][];
  extra?: number[];
  previous?: PriorityReport;
  policy: "darwin" | "none";
  now?: number;
}

const report = (workspaces: PriorityReport["workspaces"]): PriorityReport => ({ at: 1, workspaces });

const entry = (name: string, nice: number, background: boolean, backgroundPids: number[]) => ({ class: name, nice, background, procs: backgroundPids.length, stuck: 0, backgroundPids });

const runs = (): Run[] => [
  { name: "none: renice what runs hotter than its class", classes: [["a", "normal"], ["b", "low"]], policy: "none" },
  { name: "darwin: low class goes to background, the rest stay", classes: [["a", "high"], ["b", "low"]], policy: "darwin" },
  { name: "darwin: a process already in background is not sent again", classes: [["a", "low"]], previous: report({ a: entry("low", 9, true, [10, 11]) }), policy: "darwin" },
  { name: "darwin: a class that left background brings its pids back", classes: [["a", "normal"]], previous: report({ a: entry("low", 9, true, [10, 11, 12, 999]) }), policy: "darwin" },
  { name: "darwin: a workspace with no class now comes out of background", classes: [["a", "normal"]], previous: report({ b: entry("low", 9, true, [20, 21, 999]), a: entry("normal", 5, false, []) }), policy: "darwin" },
  { name: "none: background is never applied", classes: [["a", "low"], ["b", "low"]], previous: report({ a: entry("low", 9, true, [10]) }), policy: "none" },
  { name: "a raised class leaves stuck processes", classes: [["a", "high"], ["b", "normal"]], procs: PROCS.map((q) => (q.pid === 12 ? { ...q, nice: 5 } : q)), policy: "none" },
  { name: "the server and its children are never touched", classes: [["a", "low"]], extra: [50], policy: "none" },
  { name: "a workspace with no class gets nothing", classes: [], policy: "darwin" },
  { name: "an unreadable process list changes nothing", classes: [["a", "low"]], procs: null, previous: report({ a: entry("low", 9, true, [10]) }), policy: "darwin" },
  { name: "disabled: darwin releases what it held and writes an empty report", enabled: false, classes: [["a", "low"]], previous: report({ a: entry("low", 9, true, [10, 11, 999]), gone: entry("low", 9, true, [20]) }), policy: "darwin" },
  { name: "disabled: none only writes an empty report", enabled: false, classes: [["a", "low"]], previous: report({ a: entry("low", 9, true, [10]) }), policy: "none" },
  { name: "disabled: an unreadable list keeps the last report", enabled: false, classes: [], procs: null, previous: report({ a: entry("low", 9, true, [10]) }), policy: "darwin" },
  { name: "an unknown class name takes the default class", classes: [["a", "typo"]], policy: "none" },
];

const apply = (r: Run) => {
  const commands: string[][] = [];
  const written: PriorityReport[] = [];
  const procs = r.procs === null ? undefined : (r.procs ?? PROCS);

  const deps: ApplyDeps = {
    enabled: () => r.enabled ?? true,
    procs: () => procs,
    classes: () => Object.fromEntries(r.classes),
    priorityClasses: () => CLASSES,
    extraProtected: () => r.extra ?? [],
    threads: (pid) => [pid],
    previous: () => r.previous ?? { at: 0, workspaces: {} },
    run: (cmd) => {
      commands.push(cmd);
    },
    write: (w) => {
      written.push(w);
    },
    policy: r.policy === "darwin" ? BackgroundPolicy.Darwin : BackgroundPolicy.None,
    now: () => r.now ?? 1_700_000_000_000,
  };

  const result = applyPriority(deps);

  return { name: r.name, input: { procs: procs ?? null, enabled: r.enabled ?? true, classes: r.classes, extra: r.extra ?? [], previous: r.previous ?? { at: 0, workspaces: {} }, policy: r.policy, now: r.now ?? 1_700_000_000_000 }, result: result ?? null, commands, written };
};

export async function record() {
  return { classes: classCases(), protected: protectedCases(), owners: ownerCases(), procs: PROCS, classNices: NICES, apply: runs().map(apply) };
}

if (import.meta.main) {
  writeFileSync(FIXTURE, JSON.stringify(await record(), null, 1) + "\n");
}
