import { describe, expect, test } from "bun:test";
import { CODERABBIT_BIN, DEFAULT_CODERABBIT, type CodeRabbitConfig } from "../src/coderabbit";
import { type ExecResult, RESULT_FILE, reviewCoderabbit, type RunDeps, STREAM_FILE } from "../src/coderabbit-run";

const PLAN = JSON.stringify({ scope: { base: "origin/main", mode: "branch" } });
const done = (...events: object[]): ExecResult => ({ exit: 0, timedOut: false, stderr: "", stdout: events.map((e) => JSON.stringify(e)).join("\n") });
const FINDING = { type: "finding", severity: "minor", fileName: "src/a.ts", startLine: 3, comment: "c" };
const COMPLETE = { type: "complete", status: "review_completed" };

function fake(over: { config?: Partial<CodeRabbitConfig>; which?: boolean; plan?: string | undefined; exec?: (argv: string[]) => ExecResult; mergeBase?: string | undefined } = {}) {
  const files = new Map<string, string>();
  const calls: { argv: string[]; ms: number }[] = [];
  let t = 1000;

  const deps: RunDeps = {
    which: (bin) => (over.which === false ? undefined : "/bin/" + bin),
    exec: async (argv, ms) => {
      calls.push({ argv, ms });
      t += 5000;

      return (over.exec ?? ((a) => (a[1] === "auth" ? done({ type: "auth", authenticated: true }) : done(FINDING, COMPLETE))))(argv);
    },
    git: () => ("mergeBase" in over ? over.mergeBase : "base123"),
    read: (f) => ("plan" in over ? over.plan : f.endsWith("plan.json") ? PLAN : undefined),
    write: (f, text) => void files.set(f, text),
    now: () => t,
    root: "/repo",
    config: { ...DEFAULT_CODERABBIT, ...over.config },
  };

  return { deps, files, calls, result: () => JSON.parse(files.get("/d/" + RESULT_FILE) ?? "null") };
}

describe("reviewCoderabbit", () => {
  test("runs the review over the committed range with the configured flags and time limit, and writes the reviewer file", async () => {
    const w = fake({ config: { flags: ["--deep"], timeoutSeconds: 90 } });
    const r = await reviewCoderabbit("/d", w.deps);
    expect(r.status).toBe("ok");
    expect(w.calls.map((c) => c.argv)).toEqual([
      [CODERABBIT_BIN, "auth", "status", "--agent"],
      [CODERABBIT_BIN, "review", "--agent", "--committed", "--base-commit", "base123", "--deep"],
    ]);
    expect(w.calls[1]?.ms).toBe(90_000);
    expect(w.result()).toMatchObject({ persona: "coderabbit-cli", status: "ok", ms: 5000, findings: [{ severity: "nit", file: "src/a.ts", line: 3 }] });
    expect(w.files.has("/d/" + STREAM_FILE)).toBe(true);
  });

  test("a missing CLI is a skip naming the install, or a failure when enabled is true; nothing is run", async () => {
    const skip = fake({ which: false });
    expect((await reviewCoderabbit("/d", skip.deps)).status).toBe("skipped");
    expect(skip.result().reason).toContain("not on PATH");
    expect(skip.result().reason).toContain("cli.coderabbit.ai/install.sh");
    expect(skip.calls).toEqual([]);
    const need = fake({ which: false, config: { enabled: true } });
    expect((await reviewCoderabbit("/d", need.deps)).status).toBe("failed");
  });

  test("a failing auth status stops before the review", async () => {
    const w = fake({ exec: () => ({ exit: 1, timedOut: false, stdout: "not logged in", stderr: "" }) });
    const r = await reviewCoderabbit("/d", w.deps);
    expect(r.status).toBe("skipped");
    expect(r.reason).toContain("coderabbit auth login");
    expect(w.calls).toHaveLength(1);
  });

  test("a review that outlives its limit is timed-out", async () => {
    const w = fake({ exec: (a) => (a[1] === "auth" ? done({ authenticated: true }) : { exit: 124, timedOut: true, stdout: "", stderr: "" }) });
    expect((await reviewCoderabbit("/d", w.deps)).status).toBe("timed-out");
    expect(w.result().status).toBe("timed-out");
  });

  test("a program that cannot start is a failed result, not a thrown error and a missing file", async () => {
    const w = fake({
      exec: (a) => {
        if (a[1] === "auth") return done({ type: "auth", authenticated: true });

        throw new Error("spawn EACCES");
      },
    });

    await reviewCoderabbit("/d", w.deps);

    expect(w.result()).toMatchObject({ status: "failed", inScope: true });
    expect(w.result().reason).toContain("spawn EACCES");
  });

  test("an auth status that cannot run is not read as signed in or out: the review decides", async () => {
    const w = fake({
      exec: (a) => {
        if (a[1] === "auth") throw new Error("boom");

        return done(FINDING, COMPLETE);
      },
    });

    await reviewCoderabbit("/d", w.deps);

    expect(w.result().status).toBe("ok");
  });

  test("a dirty tree with no commits reviews the working tree", async () => {
    const w = fake({ plan: JSON.stringify({ scope: { base: "origin/main", mode: "working-tree" } }) });
    await reviewCoderabbit("/d", w.deps);
    expect(w.calls[1]?.argv).toContain("--include-untracked");
  });

  test("enabled false writes a skip and runs nothing; no plan is an error; no merge base is a failure", async () => {
    const off = fake({ config: { enabled: false } });
    expect((await reviewCoderabbit("/d", off.deps)).status).toBe("skipped");
    expect(off.calls).toEqual([]);
    await expect(reviewCoderabbit("/d", fake({ plan: undefined }).deps)).rejects.toThrow("run overbridge review plan");
    const nomb = fake({ mergeBase: undefined });
    expect((await reviewCoderabbit("/d", nomb.deps)).status).toBe("failed");
  });
});
