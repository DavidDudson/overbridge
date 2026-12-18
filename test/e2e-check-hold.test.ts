import { beforeAll, describe, expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { CLI, env, root, tmp, ws, useE2e } from "./helpers/e2e";

useE2e({ init: true });

const CHECK_TEST_MS = 30_000;
const cq = () => join(root, "hq");
const queue = () => join(root, ".overbridge", "check-queue");
const rootConfig = () => join(root, "config.yml");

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
  const [code, err] = await Promise.all([p.exited, new Response(p.stderr).text()]);

  return { code, err };
};

const tickets = () => (existsSync(queue()) ? readdirSync(queue()).filter((name) => name.endsWith(".json")) : []);

const held = () => tickets().filter((name) => JSON.parse(readFileSync(join(queue(), name), "utf8")).hold !== undefined);

const waitFor = async (done: () => boolean) => {
  const deadline = Date.now() + 15_000;
  let seen = done();

  while (!seen && Date.now() < deadline) {
    await Bun.sleep(25);
    seen = done();
  }

  expect(seen).toBe(true);
};

const busy = async (name: string) => {
  const release = join(tmp, `${name}.release`);
  const p = spawnCheck(script(name, waitIn(`[ -e ${release} ]`)));
  await waitFor(() => tickets().length === 1);

  return { release: () => writeFileSync(release, ""), exited: p.exited };
};

beforeAll(() => {
  expect(ws(["new", "hq", "-r", "app"]).code).toBe(0);
  writeFileSync(join(cq(), "app", "overbridge.yml"), "check-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\n  max-parallel: 1\n  wait-seconds: 60\n");
  writeFileSync(rootConfig(), "check-wake: false\ndefaults:\n  check-queue:\n    timeout-seconds: 569\n");
});

describe("a check an agent gives up on keeps its place", () => {
  test("the give-up leaves a detached run that holds the place, and a rerun replays its result", async () => {
    const ran = join(tmp, "ran-once");
    rmSync(ran, { force: true });
    const blocker = await busy("busy1");
    const queuedFrom = Date.now();
    const first = await agentCheck(script("mark1", `echo x >> ${ran}; exit 1`));
    const gaveUpAt = Date.now();
    expect(first.code).toBe(75);
    expect(first.err).toContain("runs detached once its turn comes");
    await waitFor(() => held().length === 1);
    const holder = JSON.parse(readFileSync(join(queue(), held()[0]!), "utf8"));
    expect(holder.queuedAtMs).toBeGreaterThanOrEqual(queuedFrom);
    expect(holder.queuedAtMs).toBeLessThan(gaveUpAt - 900);
    expect(existsSync(ran)).toBe(false);

    blocker.release();
    expect(await blocker.exited).toBe(0);
    await waitFor(() => tickets().length === 0);
    expect(readFileSync(ran, "utf8")).toBe("x\n");
    // the holder drops its ticket just before it records the failure, and a rerun in that gap would run the check again
    await waitFor(() => existsSync(join(root, ".overbridge", "check-failures.json")));

    const again = await agentCheck(script("mark1", `echo x >> ${ran}; exit 1`));
    expect(again.code).toBe(1);
    expect(again.err).toContain("REPLAY of a failure");
    expect(readFileSync(ran, "utf8")).toBe("x\n");
  }, CHECK_TEST_MS);

  test("a rerun while the detached run still waits joins it instead of queueing twice", async () => {
    const ran = join(tmp, "ran-join");
    rmSync(ran, { force: true });
    const blocker = await busy("busy2");
    expect((await agentCheck(script("mark2", `echo x >> ${ran}`))).code).toBe(75);
    await waitFor(() => held().length === 1);

    const rerun = spawnCheck(script("mark2", `echo x >> ${ran}`), { CLAUDECODE: "1" });
    await Bun.sleep(300);
    expect(tickets()).toHaveLength(2);
    blocker.release();
    const [code, err] = await Promise.all([rerun.exited, new Response(rerun.stderr).text()]);

    expect(code).toBe(0);
    expect(err).toContain("joining the detached run");
    expect(err).toContain("already passed");
    expect(readFileSync(ran, "utf8")).toBe("x\n");
    expect(tickets()).toEqual([]);
  }, CHECK_TEST_MS);
});

describe("a detached run whose files changed, and a check outside an agent", () => {
  test("files changed before its turn drop the detached run without running it", async () => {
    const ran = join(tmp, "ran-stale");
    rmSync(ran, { force: true });
    const blocker = await busy("busy3");
    expect((await agentCheck(script("mark3", `echo x >> ${ran}`))).code).toBe(75);
    await waitFor(() => held().length === 1);

    writeFileSync(join(cq(), "app", "edited.txt"), "changed\n");
    blocker.release();
    await waitFor(() => tickets().length === 0);
    expect(existsSync(ran)).toBe(false);
    rmSync(join(cq(), "app", "edited.txt"), { force: true });
  }, CHECK_TEST_MS);

  test("a check run outside an agent gives up as before, leaving nothing queued", async () => {
    const blocker = await busy("busy4");
    writeFileSync(join(cq(), "app", "overbridge.yml"), "check-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\n  max-parallel: 1\n  wait-seconds: 1\n");
    const p = spawnCheck(["--", "true"]);
    const [code, err] = await Promise.all([p.exited, new Response(p.stderr).text()]);
    expect(code).toBe(75);
    expect(err).not.toContain("runs detached");
    expect(held()).toEqual([]);
    blocker.release();
    expect(await blocker.exited).toBe(0);
  }, CHECK_TEST_MS);
});
