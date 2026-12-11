import { afterEach, describe, expect, test } from "bun:test";
import { type BoundDeps, bounded, deadline, DEADLINE_TICK_MS, DEFAULT_TIMEOUT_SECONDS, KILL_GRACE_MS, LATE_FIRE_SLACK_MS, TIMED_OUT_CODE, watchdog } from "../src/bounded";
import { loadRootLayers, rootConfigPath } from "../src/project-config";
import { run } from "../src/util";
import { resetTimeoutCache, timeoutMs } from "../src/timeouts";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

/** A clock the test advances; `signals` records what was sent to which pid. */
function fake() {
  let now = 0;
  const timers: { at: number; fn: () => void; live: boolean }[] = [];
  const signals: string[] = [];

  const deps: BoundDeps = {
    after(fn, ms) {
      const t = { at: now + ms, fn, live: true };
      timers.push(t);

      return () => {
        t.live = false;
      };
    },
    now: () => now,
    signal: (pid, signal) => void signals.push(`${pid}:${signal}`),
  };

  const advance = (ms: number) => {
    now += ms;

    for (const t of timers.filter((x) => x.live && x.at <= now).sort((a, b) => a.at - b.at)) {
      t.live = false;
      t.fn();
    }
  };

  const sleep = (ms: number) => {
    now += ms;
  };

  return { deps, advance, sleep, signals };
}

describe("deadline", () => {
  test("fires after its limit of awake time", () => {
    const f = fake();
    let fired = 0;
    deadline(() => fired++, 1000, f.deps);
    f.advance(999);
    expect(fired).toBe(0);
    f.advance(1);
    expect(fired).toBe(1);
  });

  test("a fire long past the limit (the machine slept) arms a fresh limit instead", () => {
    const f = fake();
    let fired = 0;
    const d = deadline(() => fired++, 1000, f.deps);
    f.advance(500);
    f.sleep(LATE_FIRE_SLACK_MS + 60_000);
    f.advance(0);
    expect(fired).toBe(0);
    expect(d.suspendedMs()).toBe(LATE_FIRE_SLACK_MS + 60_000 + 500);
    f.advance(999);
    expect(fired).toBe(0);
    f.advance(1);
    expect(fired).toBe(1);
  });

  test("a fire late by no more than the slack still fires", () => {
    const f = fake();
    let fired = 0;
    const d = deadline(() => fired++, 1000, f.deps);
    f.sleep(1000 + LATE_FIRE_SLACK_MS);
    f.advance(0);
    expect(fired).toBe(1);
    expect(d.suspendedMs()).toBe(0);
  });

  test("awake time before a sleep still counts, and a long limit fires after its awake total", () => {
    const f = fake();
    let fired = 0;
    deadline(() => fired++, 3 * DEADLINE_TICK_MS, f.deps);
    f.advance(DEADLINE_TICK_MS);
    f.sleep(LATE_FIRE_SLACK_MS * 3);
    f.advance(DEADLINE_TICK_MS);
    expect(fired).toBe(0);
    f.advance(DEADLINE_TICK_MS);
    expect(fired).toBe(0);
    f.advance(DEADLINE_TICK_MS);
    expect(fired).toBe(1);
  });

  test("repeated sleeps pause the limit rather than restart it", () => {
    const f = fake();
    let fired = 0;
    deadline(() => fired++, 2 * DEADLINE_TICK_MS, f.deps);
    f.advance(DEADLINE_TICK_MS);
    f.sleep(LATE_FIRE_SLACK_MS * 2);
    f.advance(0);
    f.sleep(LATE_FIRE_SLACK_MS * 2);
    f.advance(DEADLINE_TICK_MS);
    expect(fired).toBe(0);
    f.advance(DEADLINE_TICK_MS);
    expect(fired).toBe(1);
  });

  test("cancel after a sleep cancels the fresh limit", () => {
    const f = fake();
    let fired = 0;
    const d = deadline(() => fired++, 1000, f.deps);
    f.sleep(LATE_FIRE_SLACK_MS * 10);
    f.advance(0);
    d.cancel();
    f.advance(10_000);
    expect(fired).toBe(0);
  });
});

describe("watchdog", () => {
  test("a child that outlives its limit gets TERM, then KILL after the grace", () => {
    const f = fake();
    const dog = watchdog({ pid: 7 }, 1000, f.deps);
    f.advance(999);
    expect(dog.fired()).toBe(false);
    f.advance(1);
    expect(dog.fired()).toBe(true);
    expect(f.signals).toEqual(["7:SIGTERM"]);
    f.advance(KILL_GRACE_MS);
    expect(f.signals).toEqual(["7:SIGTERM", "7:SIGKILL"]);
  });

  test("cancel before the limit sends nothing, and cancel after TERM spares the KILL", () => {
    const f = fake();
    watchdog({ pid: 1 }, 1000, f.deps).cancel();
    f.advance(10_000);
    expect(f.signals).toEqual([]);

    const g = fake();
    const dog = watchdog({ pid: 2 }, 1000, g.deps);
    g.advance(1000);
    dog.cancel();
    g.advance(KILL_GRACE_MS);
    expect(g.signals).toEqual(["2:SIGTERM"]);
  });
});

describe("watchdog across a sleep", () => {
  test("a child whose limit spanned a sleep gets a fresh limit, not a TERM on waking", () => {
    const f = fake();
    const dog = watchdog({ pid: 9 }, 1000, f.deps);
    f.sleep(LATE_FIRE_SLACK_MS * 4);
    f.advance(0);
    expect(dog.fired()).toBe(false);
    expect(f.signals).toEqual([]);
    f.advance(1000);
    expect(f.signals).toEqual(["9:SIGTERM"]);
  });
});

describe("bounded", () => {
  test("resolves the exit code of a child that finishes in time", async () => {
    const f = fake();

    expect(await bounded({ pid: 3, exited: Promise.resolve(2) }, 1000, f.deps)).toBe(2);
    f.advance(10_000);
    expect(f.signals).toEqual([]);
  });

  test("reports 124 for a child killed on its limit", async () => {
    const f = fake();
    let exit: (code: number) => void = () => undefined;
    const exited = new Promise<number>((resolve) => (exit = resolve));
    const result = bounded({ pid: 4, exited }, 500, f.deps);
    f.advance(500);
    exit(143);

    expect(await result).toBe(TIMED_OUT_CODE);
    expect(f.signals).toEqual(["4:SIGTERM"]);
  });
});

describe("timeoutMs", () => {
  afterEach(() => {
    rmSync(rootConfigPath(), { force: true });
    resetTimeoutCache();
  });

  test("defaults, then the root timeouts block, cached for 30 s", () => {
    const file = rootConfigPath();
    mkdirSync(dirname(file), { recursive: true });
    rmSync(file, { force: true });
    resetTimeoutCache();
    expect(timeoutMs("pass", () => 1_000)).toBe(DEFAULT_TIMEOUT_SECONDS.pass * 1000);

    writeFileSync(file, "timeouts:\n  pass-seconds: 9\n  gh-seconds: 4\n");
    expect(timeoutMs("pass", () => 2_000)).toBe(DEFAULT_TIMEOUT_SECONDS.pass * 1000);
    expect(timeoutMs("pass", () => 31_001)).toBe(9000);
    expect(timeoutMs("gh", () => 31_002)).toBe(4000);
    expect(timeoutMs("git", () => 31_003)).toBe(DEFAULT_TIMEOUT_SECONDS.git * 1000);
  });

  test("a broken root config leaves the defaults", () => {
    const file = rootConfigPath();
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, "timeouts:\n  pass-seconds: soon\n");
    resetTimeoutCache();
    expect(timeoutMs("refresh")).toBe(DEFAULT_TIMEOUT_SECONDS.refresh * 1000);
    expect(() => loadRootLayers()).toThrow(/timeouts/);
  });

  test("an unknown key is a config error", () => {
    const file = rootConfigPath();
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, "timeouts:\n  sometimes-seconds: 3\n");
    expect(() => loadRootLayers()).toThrow(/sometimes-seconds/);
  });
});

describe("timeouts block bounds", () => {
  const load = (body: string) => {
    mkdirSync(dirname(rootConfigPath()), { recursive: true });
    writeFileSync(rootConfigPath(), body);

    return loadRootLayers();
  };

  afterEach(() => rmSync(rootConfigPath(), { force: true }));

  test("1 and 3600 are accepted", () => {
    expect(load("timeouts:\n  job-seconds: 1\n  pass-seconds: 3600\n").timeouts).toMatchObject({ job: 1, pass: 3600, gh: DEFAULT_TIMEOUT_SECONDS.gh });
  });

  test.each(["0", "-1", "1.5", "3601", "soon"])("%s is an error", (value) => {
    expect(() => load(`timeouts:\n  git-seconds: ${value}\n`)).toThrow("timeouts.git-seconds");
  });

  test("a scalar block is an error", () => {
    expect(() => load("timeouts: 5\n")).toThrow("timeouts");
  });
});

describe("run", () => {
  test("a hung command is killed and reported as 124", () => {
    const started = Date.now();
    const r = run(["sleep", "5"], { timeoutMs: 100 });

    expect(r).toMatchObject({ ok: false, code: TIMED_OUT_CODE });
    expect(r.stderr).toContain("timed out");
    expect(Date.now() - started).toBeLessThan(3000);
  });

  test("a quick command with the override still succeeds", () => {
    expect(run(["echo", "hi"], { timeoutMs: 5000 })).toMatchObject({ ok: true, stdout: "hi" });
  });
});

describe("real process groups", () => {
  test("a detached child and its grandchild are gone after the limit", async () => {
    const child = Bun.spawn({ cmd: ["sh", "-c", "sleep 30 & echo $!; wait"], stdin: "ignore", stdout: "pipe", stderr: "ignore", detached: true });
    const reader = child.stdout.getReader();
    const grandchild = Number(new TextDecoder().decode((await reader.read()).value).trim());

    expect(await bounded(child, 200)).toBe(TIMED_OUT_CODE);
    await Bun.sleep(200);

    expect(() => process.kill(grandchild, 0)).toThrow();
  });
});
