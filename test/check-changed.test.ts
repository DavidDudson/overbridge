import { describe, expect, test } from "bun:test";
import { checkChanged, type ChangedPlan, nxStep, type StepResult } from "../src/check-changed";

const plan: ChangedPlan = { repo: "web", base: "origin/main", targets: ["lint", "typecheck", "test"], nx: true, commands: {} };

const ok = (output = ""): StepResult => ({ code: 0, output, wallMs: 10 });

/** A fake runner: answers each command line by its prefix, and remembers every one. */
function runner(answers: Record<string, StepResult>) {
  const seen: string[] = [];
  const logs: string[] = [];

  return {
    seen,
    logs,
    deps: {
      step: async (cmd: string[]) => {
        const line = cmd.join(" ");
        seen.push(line);

        return Object.entries(answers).find(([prefix]) => line.startsWith(prefix))?.[1] ?? ok();
      },
      log: (l: string) => logs.push(l),
    },
  };
}

const list = (...projects: string[]): StepResult => ok(JSON.stringify(projects));

describe("nxStep", () => {
  test("narrows only a test target, with the base filled in", () => {
    expect(nxStep(plan, "portal", "lint")).toEqual(["nx", "run", "portal:lint", "--output-style=static"]);
    expect(nxStep(plan, "portal", "test")).toEqual(["nx", "run", "portal:test", "--output-style=static", "--changed", "origin/main"]);
    expect(nxStep({ ...plan, testArgs: ["--changedSince={base}"] }, "portal", "test").at(-1)).toBe("--changedSince=origin/main");
  });
});

describe("checkChanged, queued steps", () => {
  const queued: StepResult = { code: 75, output: "queued", wallMs: 1, queued: true };

  test("a queued target is listed as queued, gets no rerun line, and the run exits 75", async () => {
    const r = runner({ "nx show projects": list("a", "b"), "nx run a:lint": queued });
    const code = await checkChanged({ ...plan, targets: ["lint"] }, r.deps);
    const text = r.logs.join("\n");

    expect(code).toBe(75);
    expect(text).toContain("a:lint");
    expect(text).toContain("1 queued");
    expect(text).not.toContain("rerun only what failed");
  });

  test("a failure beside a queued target exits 1 and reruns only the failure", async () => {
    const r = runner({ "nx show projects": list("a", "b"), "nx run a:lint": queued, "nx run b:lint": { code: 2, output: "bad", wallMs: 1 } });
    const code = await checkChanged({ ...plan, targets: ["lint"] }, r.deps);
    const text = r.logs.join("\n");

    expect(code).toBe(1);
    expect(text).toContain("nx run b:lint");
    expect(text).not.toContain("-- nx run a:lint");
  });

  test("a queued run-many is reported as queued, not as a failure", async () => {
    const r = runner({ "nx show projects --affected": list("a"), "nx run-many": queued });

    expect(await checkChanged({ ...plan, split: false }, r.deps)).toBe(75);
    expect(r.logs.join("\n")).not.toContain("rerun only what failed");
  });
});

describe("checkChanged, Nx split", () => {
  test("runs one check per changed project and target, only where the project has the target", async () => {
    const r = runner({
      "nx show projects --affected --base=origin/main --withTarget=lint": list("portal", "ui"),
      "nx show projects --affected --base=origin/main --withTarget=typecheck": list("portal"),
      "nx show projects --affected --base=origin/main --withTarget=test": list("ui"),
    });

    expect(await checkChanged(plan, r.deps)).toBe(0);
    expect(r.seen.filter((l) => l.startsWith("nx run "))).toEqual([
      "nx run portal:lint --output-style=static",
      "nx run ui:lint --output-style=static",
      "nx run portal:typecheck --output-style=static",
      "nx run ui:test --output-style=static --changed origin/main",
    ]);
  });

  test("runs every check to the end after a failure and exits with the timeout code", async () => {
    const r = runner({
      "nx show projects --affected --base=origin/main --withTarget=lint": list("a", "b"),
      "nx show projects": list(),
      "nx run a:lint": { code: 124, output: "stopped", wallMs: 5 },
    });

    expect(await checkChanged({ ...plan, targets: ["lint"] }, r.deps)).toBe(124);
    expect(r.seen).toContain("nx run b:lint --output-style=static");
  });

  test("nothing changed is a pass, and an unreadable list is a failure, never a pass", async () => {
    expect(await checkChanged(plan, runner({ "nx show projects": list() }).deps)).toBe(0);
    expect(await checkChanged(plan, runner({ "nx show projects": { code: 1, output: "boom", wallMs: 1 } }).deps)).not.toBe(0);
  });

  test("split: false keeps the single run-many", async () => {
    const r = runner({ "nx show projects --affected": list("a") });
    await checkChanged({ ...plan, split: false }, r.deps);

    expect(r.seen.some((l) => l.startsWith("nx run-many -t lint typecheck test -p a"))).toBe(true);
  });
});
