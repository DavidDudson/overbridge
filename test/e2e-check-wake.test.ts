import { beforeAll, describe, expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { CLI, env, root, tmp, ws, useE2e } from "./helpers/e2e";

useE2e({ init: true });

describe("an agent's queued check wakes it instead of waiting", () => {
  const CHECK_TEST_MS = 30_000;
  const cq = () => join(root, "wq");
  const queue = () => join(root, ".overbridge", "check-queue");
  const wakeFile = () => join(root, ".overbridge", "check-wake", "wq.json");

  const script = (name: string, body: string) => {
    const file = join(tmp, `${name}.sh`);
    writeFileSync(file, body);

    return ["--", "sh", file];
  };

  const waitIn = (condition: string) => `i=0; until ${condition}; do i=$((i+1)); [ $i -gt 400 ] && exit 1; sleep 0.05; done`;

  const spawnCheck = (args: string[], extraEnv: Record<string, string> = {}) =>
    Bun.spawn({ cmd: [process.execPath, CLI, "check", ...args], cwd: cq(), env: { ...env(), ...extraEnv }, stdout: "pipe", stderr: "pipe" });

  const agentCheck = async (args: string[]) => {
    const p = spawnCheck(args, { CLAUDECODE: "1" });
    const started = Date.now();
    const [code, err] = await Promise.all([p.exited, new Response(p.stderr).text()]);

    return { code, err, tookMs: Date.now() - started };
  };

  const tickets = () => (existsSync(queue()) ? readdirSync(queue()).filter((name) => name.endsWith(".json")) : []);

  const wake = () => (existsSync(wakeFile()) ? JSON.parse(readFileSync(wakeFile(), "utf8")) : { batches: [] });

  const entries = () => wake().batches.flatMap((b: { entries: { command: string; result?: { outcome: string; exit: number; tail: string } }[] }) => b.entries);

  const waitFor = async (done: () => boolean) => {
    const deadline = Date.now() + 15_000;
    let seen = done();

    while (!seen && Date.now() < deadline) {
      await Bun.sleep(25);
      seen = done();
    }

    expect(seen).toBe(true);
  };

  beforeAll(() => {
    expect(ws(["new", "wq", "-r", "app"]).code).toBe(0);
    writeFileSync(join(cq(), "app", "overbridge.yml"), "check-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\n  max-parallel: 1\n  wait-seconds: 60\n");
    writeFileSync(join(root, "config.yml"), "check-wake:\n  agent-wait-seconds: 1\ndefaults:\n  check-queue:\n    timeout-seconds: 569\n");
  });

  test("the check detaches after the short wait, a rerun returns at once, and the holder records the result for the wake", async () => {
    const release = join(tmp, "wake.release");
    const blocker = spawnCheck(script("blocker", waitIn(`[ -e ${release} ]`)));
    await waitFor(() => tickets().length === 1);

    const first = await agentCheck(script("woken", "echo hello"));
    expect(first.code, first.err).toBe(75);
    expect(first.err).toContain("typed into this session when it ends");
    expect(first.tookMs).toBeLessThan(10_000);
    await waitFor(() => entries().length === 1);

    const again = await agentCheck(script("woken", "echo hello"));
    expect(again.code).toBe(75);
    expect(again.err).toContain("End your turn now");
    // the rerun waits in a batch of its own, so what it queued with is reported with it
    expect(entries()).toHaveLength(2);
    expect(entries().every((e: { result?: unknown }) => e.result === undefined)).toBe(true);

    writeFileSync(release, "");
    expect(await blocker.exited).toBe(0);
    await waitFor(() => entries().every((e: { result?: unknown }) => e.result !== undefined));
    expect(entries().map((e: { result?: { outcome: string } }) => e.result?.outcome)).toEqual(["passed", "passed"]);
  }, CHECK_TEST_MS);

  test("a held check that fails records its exit and the end of its output", async () => {
    const release = join(tmp, "wake-fail.release");
    const blocker = spawnCheck(script("blocker2", waitIn(`[ -e ${release} ]`)));
    await waitFor(() => tickets().length === 1);

    const failed = await agentCheck(script("failing", "echo marker-line; exit 3"));
    expect(failed.code, failed.err).toBe(75);
    const failing = () => entries().find((e: { command: string }) => e.command.includes("failing"));
    await waitFor(() => failing() !== undefined);

    writeFileSync(release, "");
    expect(await blocker.exited).toBe(0);
    await waitFor(() => failing()?.result !== undefined);
    expect(failing()?.result).toMatchObject({ outcome: "failed", exit: 3 });
    expect(failing()?.result?.tail).toContain("marker-line");
  }, CHECK_TEST_MS);
});
