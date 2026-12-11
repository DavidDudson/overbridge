import { describe, expect, test } from "bun:test";
import { passTickCommand, runPasses, tickError, type TickDeps } from "../src/pass-tick";
import { countGh } from "../src/job-meter";
import type { ProcInfo } from "../src/proc";
import type { UsageSample } from "../src/usage-sample";

const procs: ProcInfo[] = [];
const sample: UsageSample = { snapshot: { at: 1, groups: [], cpuSeconds: {} }, cpuMeasured: true };

function fake(over: Partial<TickDeps> = {}) {
  const calls: string[] = [];
  const errors: string[] = [];

  const deps: TickDeps = {
    listProcs: () => {
      calls.push("list");

      return procs;
    },
    usage: () => {
      calls.push("usage");

      return sample;
    },
    reap: (p) => {
      calls.push(p() === procs ? "reap:shared" : "reap:other");
    },
    reclaim: (s) => {
      calls.push(s() === sample ? "reclaim:usage" : "reclaim:other");
    },
    priority: () => {
      calls.push("priority");
    },
    error: (m) => errors.push(m),
    ...over,
  };

  return { deps, calls, errors };
}

describe("runPasses", () => {
  test("one process list serves usage, reap and reclaim, run in pass order", async () => {
    const { deps, calls } = fake();

    expect(await runPasses(["priority", "reclaim", "reap", "usage"], deps)).toBe(0);
    expect(calls).toEqual(["list", "usage", "reap:shared", "reclaim:usage", "priority"]);
  });

  test("priority alone reads no process list", async () => {
    const { deps, calls } = fake();

    await runPasses(["priority"], deps);

    expect(calls).toEqual(["priority"]);
  });

  test("reclaim without a usage pass samples the shared list itself", async () => {
    const { deps, calls } = fake();

    await runPasses(["reclaim"], deps);

    expect(calls).toEqual(["list", "usage", "reclaim:usage"]);
  });

  test("a failing usage pass does not stop the others, and reclaim samples again", async () => {
    let first = true;

    const { deps, calls, errors } = fake({
      usage: () => {
        calls.push("usage");
        const s = first ? undefined : sample;

        first = false;

        return s;
      },
    });

    expect(await runPasses(["usage", "reap", "reclaim"], deps)).toBe(1);
    expect(calls).toEqual(["list", "usage", "reap:shared", "usage", "reclaim:usage"]);
    expect(errors).toEqual(["overbridge pass-tick: usage pass failed: could not sample processes"]);
  });

  test("an unreadable process list fails every pass that needs it but still runs priority", async () => {
    const { deps, calls, errors } = fake({ listProcs: () => undefined });

    expect(await runPasses(["usage", "reap", "reclaim", "priority"], deps)).toBe(3);
    expect(calls).toEqual(["priority"]);
    expect(errors).toHaveLength(3);
  });

  test("a throwing pass is counted and the next one still runs", async () => {
    const { deps, calls, errors } = fake({
      reap: () => {
        throw new Error("boom");
      },
    });

    expect(await runPasses(["usage", "reap", "reclaim"], deps)).toBe(1);
    expect(calls).toEqual(["list", "usage", "reclaim:usage"]);
    expect(errors).toEqual(["overbridge pass-tick: reap pass failed: boom"]);
  });

  test("a failed pass hands on its name and what it threw, so the cause is not lost with the child's stderr", async () => {
    const failures: { pass: string; message: string }[] = [];

    const { deps } = fake({
      reap: () => {
        throw new Error("boom");
      },
      error: (_m, failure) => void (failure && failures.push({ pass: failure.pass, message: failure.err instanceof Error ? failure.err.message : String(failure.err) })),
    });

    await runPasses(["usage", "reap"], deps);
    expect(failures).toEqual([{ pass: "reap", message: "boom" }]);
  });
});

describe("tickError", () => {
  test("a failed pass reaches the engine errors under its own component, a thrown string as an Error", () => {
    const reported: { component: string; message: string; same: boolean; what?: string }[] = [];
    const boom = new Error("boom");

    const handle = tickError(
      (component, err, ctx) => void reported.push({ component, message: err instanceof Error ? err.message : String(err), same: err === boom, what: ctx?.what }),
      () => undefined,
    );

    handle("reap failed", { pass: "reap", err: boom });
    handle("usage failed", { pass: "usage", err: "no sample" });
    handle("plain message");

    expect(reported).toEqual([
      { component: "pass-tick.reap", message: "boom", same: true, what: "reap pass" },
      { component: "pass-tick.usage", message: "no sample", same: false, what: "usage pass" },
    ]);
  });
});

describe("passTickCommand", () => {
  test("an unknown pass is refused with exit 2 and runs nothing", async () => {
    const { deps, calls, errors } = fake();

    expect(await passTickCommand(["usage", "nope"], deps)).toBe(2);
    expect(calls).toEqual([]);
    expect(errors[0]).toContain("unknown pass nope");
  });

  test("exits 1 when a pass failed", async () => {
    const { deps } = fake({ listProcs: () => undefined });

    expect(await passTickCommand(["usage"], deps)).toBe(1);
  });
});

describe("job records", () => {
  test("each pass is timed and a failed one is recorded as an error", async () => {
    const jobs: [string, boolean][] = [];
    const { deps } = fake({ job: (name, _ms, ok) => jobs.push([name, ok]), reap: () => { throw new Error("boom"); }, error: () => undefined });

    expect(await runPasses(["usage", "reap", "priority"], deps)).toBe(1);
    expect(jobs).toEqual([["usage", true], ["reap", false], ["priority", true]]);
  });

  test("each pass gets its own cost, not the tick's", async () => {
    const gh: [string, number][] = [];
    const { deps } = fake({ job: (name, _ms, _ok, use) => gh.push([name, use.gh]), reap: () => countGh() });

    await runPasses(["usage", "reap", "priority"], deps);
    expect(gh).toEqual([["usage", 0], ["reap", 1], ["priority", 0]]);
  });
});
