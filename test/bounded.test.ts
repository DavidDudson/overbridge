import { describe, expect, test } from "bun:test";
import { type BoundDeps, bounded, DEFAULT_TIMEOUT_SECONDS, KILL_GRACE_MS, TIMED_OUT_CODE, watchdog } from "../src/bounded";
import { loadRootLayers, rootConfigPath } from "../src/project-config";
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
    signal: (pid, signal) => void signals.push(`${pid}:${signal}`),
  };

  const advance = (ms: number) => {
    now += ms;

    for (const t of timers.filter((x) => x.live && x.at <= now).sort((a, b) => a.at - b.at)) {
      t.live = false;
      t.fn();
    }
  };

  return { deps, advance, signals };
}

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
    rmSync(file, { force: true });
    resetTimeoutCache();
  });

  test("a broken root config leaves the defaults", () => {
    const file = rootConfigPath();
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, "timeouts:\n  pass-seconds: soon\n");
    resetTimeoutCache();
    expect(timeoutMs("refresh")).toBe(DEFAULT_TIMEOUT_SECONDS.refresh * 1000);
    expect(() => loadRootLayers()).toThrow(/timeouts/);
    rmSync(file, { force: true });
    resetTimeoutCache();
  });

  test("an unknown key is a config error", () => {
    const file = rootConfigPath();
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, "timeouts:\n  sometimes-seconds: 3\n");
    expect(() => loadRootLayers()).toThrow(/sometimes-seconds/);
    rmSync(file, { force: true });
  });
});
