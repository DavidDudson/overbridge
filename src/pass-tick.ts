import { type PassName, PASS_ORDER, isPassName } from "./pass-schedule";
import { listProcInfo, type ProcInfo } from "./proc";
import { readUsage, USAGE_MAX_AGE_MS } from "./usage-file";
import { sampleUsage, storeSample } from "./usage-sample";
import { selfCommand } from "./paths";
import { spawnCwd } from "./util";
import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import type { UsageSnapshot } from "./proc-usage";

/** Run the passes named in `args` in one process: one process list serves usage, reclaim (and its machine loop) and reap. */
export async function passTickCommand(args: readonly string[]): Promise<number> {
  const bad = args.filter((a) => !isPassName(a));

  if (bad.length) {
    console.error(`overbridge pass-tick: unknown pass ${bad.join(" ")}. Usage: overbridge pass-tick [${PASS_ORDER.join("|")}]...`);

    return 2;
  }

  const wanted = PASS_ORDER.filter((p) => args.includes(p));
  const needsProcs = wanted.some((p) => p !== "priority");
  const procs: ProcInfo[] | undefined = needsProcs ? listProcInfo() : undefined;
  let failed = 0;

  const run = async (name: PassName, pass: () => void | Promise<void>) => {
    try {
      await pass();
    } catch (e) {
      failed += 1;
      console.error(`overbridge pass-tick: ${name} pass failed: ${e instanceof Error ? e.message : String(e)}`);
    }
  };

  // the usage sample is the one the others read, so it is taken once and handed on
  let usage: { snapshot: UsageSnapshot; cpuMeasured: boolean } | undefined;

  for (const name of wanted) {
    if (name !== "priority" && !procs) {
      failed += 1;
      console.error(`overbridge pass-tick: ${name} pass skipped: could not list processes`);
      continue;
    }

    if (name === "usage") {
      await run(name, () => {
        const previous = readUsage();
        const snapshot = sampleUsage(previous, procs);

        if (!snapshot) throw new Error("could not list processes");

        storeSample(snapshot);
        usage = { snapshot, cpuMeasured: previous !== undefined && Date.now() - previous.at < USAGE_MAX_AGE_MS * 2 };
      });
    } else if (name === "reclaim") {
      const { reclaimCommand } = await import("./reclaim-run");
      await run(name, async () => {
        // with no sample of this tick, reclaim takes its own from the shared list
        const sample = usage ? () => usage : undefined;
        await reclaimCommand(["apply"], sample);
      });
    } else if (name === "reap") {
      const { reapCommand } = await import("./reap");
      await run(name, () => {
        reapCommand([], () => procs);
      });
    } else {
      const { priorityCommand } = await import("./cpu-priority-run");
      await run(name, () => priorityCommand(["apply"]));
    }
  }

  return failed ? 1 : 0;
}

/** Start one detached child for `names`, so no scan or kill holds up the server. Resolves to its exit code. */
export async function startPassTick(names: readonly PassName[]): Promise<number> {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "pass-tick", ...names], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("job"));
}
