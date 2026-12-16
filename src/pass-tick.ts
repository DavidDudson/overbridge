import { isPassName, PASS_ORDER, type PassName } from "./pass-schedule";
import { listProcInfo, type ProcInfo } from "./proc";
import { sampleMeasured, storeSample, type UsageSample } from "./usage-sample";
import { selfCommand } from "./paths";
import { spawnCwd } from "./util";
import { bounded } from "./bounded";
import { recordRun } from "./job-record";
import { type JobUse, startMeter } from "./job-meter";
import { timeoutMs } from "./timeouts";
import { reportError } from "./engine-error";

/** What a tick runs; real ones are in `defaultTickDeps`, so a test can count the process scans. */
export interface TickDeps {
  listProcs: () => ProcInfo[] | undefined;
  /** Sample from the list, store it and hand it on; undefined when the list cannot be sampled. */
  usage: (procs: ProcInfo[]) => UsageSample | undefined;
  reap: (procs: () => ProcInfo[] | undefined) => void | Promise<void>;
  reclaim: (sample: () => UsageSample | undefined) => void | Promise<void>;
  priority: () => void | Promise<void>;
  error: (message: string, failure?: { pass: PassName; err: unknown }) => void;
  /** Record how long a pass took and whether it ran clean (`history --by jobs`). Optional: a test that does not count them passes none. */
  job?: (name: PassName, ms: number, ok: boolean, use: JobUse) => void;
}

/** Run `names` in pass order in one process: one process list serves usage, reap and reclaim (with its machine loop). Resolves to the failure count. */
export async function runPasses(names: readonly PassName[], deps: TickDeps): Promise<number> {
  const wanted = PASS_ORDER.filter((p) => names.includes(p));
  // the shared process scan is measured with the first pass, once, so its cpu is not lost or counted twice
  let first: { started: number; stop: () => JobUse } | undefined = { started: Date.now(), stop: startMeter() };
  const procs = wanted.some((p) => p !== "priority") ? deps.listProcs() : undefined;
  let usage: UsageSample | undefined;
  let failed = 0;

  for (const name of wanted) {
    const { started, stop } = first ?? { started: Date.now(), stop: startMeter() };
    first = undefined;
    let ok = true;

    try {
      if (name === "priority") {
        await deps.priority();
      } else if (!procs) {
        throw new Error("could not list processes");
      } else if (name === "usage") {
        usage = deps.usage(procs);

        if (!usage) throw new Error("could not sample processes");
      } else if (name === "reap") {
        await deps.reap(() => procs);
      } else {
        // with no usage sample this tick, reclaim samples the shared list itself
        const taken = usage;

        await deps.reclaim(() => taken ?? deps.usage(procs));
      }
    } catch (e) {
      failed += 1;
      ok = false;
      deps.error(`overbridge pass-tick: ${name} pass failed: ${e instanceof Error ? e.message : String(e)}`, { pass: name, err: e });
    }

    deps.job?.(name, Date.now() - started, ok, stop());
  }

  return failed;
}

export const tickError =
  (report: typeof reportError = reportError, print: (message: string) => void = console.error): TickDeps["error"] =>
  (message, failure) => {
    print(message);

    if (failure) {
      // the server starts this child with stderr ignored, so the engine errors are the only place the cause survives
      report(`pass-tick.${failure.pass}`, failure.err instanceof Error ? failure.err : new Error(String(failure.err)), { what: `${failure.pass} pass` });
    }
  };

const defaultTickDeps = (): TickDeps => ({
  listProcs: () => listProcInfo(),
  usage: (procs) => {
    const sample = sampleMeasured(procs);

    if (sample) storeSample(sample.snapshot);

    return sample;
  },
  reap: async (procs) => {
    const { reapCommand } = await import("./reap");
    reapCommand([], procs);
  },
  reclaim: async () => {
    const { startReclaimPass } = await import("./reclaim-run");

    if (await startReclaimPass()) throw new Error("overbridge reclaim apply failed");
  },
  priority: async () => {
    const { startPriorityPass } = await import("./cpu-priority-run");

    if (await startPriorityPass()) throw new Error("overbridge priority apply failed");
  },
  error: tickError(),
  job: (name, ms, ok, use) => recordRun(name, ms, ok, undefined, use),
});

/** `overbridge pass-tick [usage|reap|reclaim|priority]...`: the passes the server found due, in one process. */
export async function passTickCommand(args: readonly string[], deps: TickDeps = defaultTickDeps()): Promise<number> {
  const bad = args.filter((a) => !isPassName(a));

  if (bad.length) {
    deps.error(`overbridge pass-tick: unknown pass ${bad.join(" ")}. Usage: overbridge pass-tick [${PASS_ORDER.join("|")}]...`);

    return 2;
  }

  return (await runPasses(args.filter(isPassName), deps)) ? 1 : 0;
}

/** Start one detached child for `names`, so no scan or kill holds up the server. Resolves to its exit code. */
export async function startPassTick(names: readonly PassName[]): Promise<number> {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "pass-tick", ...names], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("job"));
}
