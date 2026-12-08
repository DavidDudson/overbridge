import { describe, expect, test } from "bun:test";
import { argvClass, createLogger, defaultLogConfig, describeError, fingerprint, type LogConfig, type LogFile, type LogFs, MB, parseAge, parseBytes, planRetention, topFrame } from "../src/log";

class FakeFs implements LogFs {
  files = new Map<string, string>();
  fail = false;
  mkdir() {}
  async append(path: string, data: string) {
    if (this.fail) throw new Error("disk full");
    this.files.set(path, (this.files.get(path) ?? "") + data);
  }
  appendSync(path: string, data: string) {
    this.files.set(path, (this.files.get(path) ?? "") + data);
  }
  size = (p: string) => this.files.get(p)?.length ?? 0;
  list = () => [];
  remove = () => {};
}

function harness(config: Partial<LogConfig> = {}) {
  const fs = new FakeFs();
  const timers: (() => void)[] = [];
  let now = Date.parse("2026-01-01T00:00:00Z");
  const cfg = { ...defaultLogConfig(), ...config };
  const logger = createLogger({ fs, now: () => now, later: (fn) => void timers.push(fn), dir: "/logs", config: () => cfg, component: "server", ws: "ws1", pid: 7, session: "s1", build: "v1", });

  const run = async () => {
    while (timers.length) timers.shift()?.();
    await Promise.resolve();
    await Promise.resolve();
  };

  return { fs, logger, run, tick: (ms: number) => (now += ms) };
}

describe("logger", () => {
  test("writes one structured line per event, buffered until the timer", async () => {
    const h = harness();
    h.logger.info("hello");
    h.logger.warn("careful", { op: { cmd: "git", argv: "git fetch", exit: 128, ms: 12, timeout: false } });
    expect(h.fs.files.size).toBe(0);
    await h.run();
    const lines = [...h.fs.files.values()].join("").trim().split("\n").map((l) => JSON.parse(l));
    expect(lines).toHaveLength(2);
    expect(lines[0]).toMatchObject({ ts: "2026-01-01T00:00:00.000Z", level: "info", component: "server", ws: "ws1", pid: 7, session: "s1", build: "v1", msg: "hello" });
    expect(lines[1].op).toEqual({ cmd: "git", argv: "git fetch", exit: 128, ms: 12, timeout: false });
  });

  test("drops lines below the level", async () => {
    const h = harness({ level: "warn" });
    h.logger.info("no");
    h.logger.debug("no");
    h.logger.error("yes");
    await h.run();
    expect([...h.fs.files.values()].join("").trim().split("\n")).toHaveLength(1);
  });

  test("redacts secrets in messages and stacks", async () => {
    const h = harness();
    h.logger.error("failed GITHUB_TOKEN=abc123secret", { err: new Error("Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123") });
    await h.run();
    const text = [...h.fs.files.values()].join("");
    expect(text).not.toContain("abc123secret");
    expect(text).not.toContain("ghp_abcdefghijkl");
  });

  test("starts a new file past the size cap", async () => {
    const h = harness({ maxSize: 300 });

    for (let i = 0; i < 6; i++) h.logger.info("x".repeat(100));
    await h.run();
    await h.run();
    await h.run();
    expect(h.fs.files.size).toBeGreaterThan(1);

    for (const data of h.fs.files.values()) expect(data.length).toBeLessThanOrEqual(600);
    expect([...h.fs.files.keys()][0]).toBe("/logs/server.s1.1.log");
  });

  test("flush writes the buffer synchronously", () => {
    const h = harness();
    h.logger.info("bye");
    h.logger.flush();
    expect([...h.fs.files.values()].join("")).toContain("bye");
  });

  test("never throws when the disk fails", async () => {
    const h = harness();
    h.fs.fail = true;
    expect(() => h.logger.error("x")).not.toThrow();
    await h.run();
    expect(() => h.logger.flush()).not.toThrow();
  });
});

describe("retention", () => {
  const HOUR = 3_600_000;
  const NOW = 100 * HOUR;
  const cfg: LogConfig = { level: "info", maxSize: MB, maxFiles: 2, maxTotal: 100, maxAge: 50 * HOUR };
  // `age` is how long ago the file was last written
  const f = (path: string, component: string, bytes: number, age: number): LogFile => ({ path, component, bytes, mtimeMs: NOW - age });

  test("expires by age", () => {
    expect(planRetention([f("a", "x", 1, 60 * HOUR), f("b", "x", 1, 2 * HOUR)], cfg, NOW)).toEqual(["a"]);
  });

  test("keeps maxFiles per component, newest first", () => {
    const files = [f("a", "x", 1, 4 * HOUR), f("b", "x", 1, 3 * HOUR), f("c", "x", 1, 2 * HOUR), f("d", "y", 1, 4 * HOUR)];
    expect(planRetention(files, cfg, NOW)).toEqual(["a"]);
  });

  test("deletes the oldest until the total fits, never an open file", () => {
    const files = [f("a", "x", 60, 4 * HOUR), f("b", "y", 60, 3 * HOUR), f("c", "z", 60, 2 * HOUR)];
    expect(planRetention(files, cfg, NOW)).toEqual(["a", "b"]);
    expect(planRetention(files, cfg, NOW, new Set(["a"]))).toEqual(["b", "c"]);
  });

  test("a file written lately may be another live process's, so the caps leave it", () => {
    const files = [f("a", "x", 60, 4 * HOUR), f("b", "x", 60, 60_000), f("c", "x", 60, 30_000), f("d", "x", 60, 10_000)];
    expect(planRetention(files, cfg, NOW)).toEqual(["a"]);
  });
});

describe("helpers", () => {
  test("parseBytes and parseAge", () => {
    expect(parseBytes("5MB")).toBe(5 * MB);
    expect(parseBytes("512k")).toBe(512 * 1024);
    expect(parseBytes(2048)).toBe(2048);
    expect(parseBytes("lots")).toBeUndefined();
    expect(parseAge("14d")).toBe(14 * 86_400_000);
    expect(parseAge("12h")).toBe(12 * 3_600_000);
    expect(parseAge(2)).toBe(2 * 86_400_000);
    expect(parseAge("soon")).toBeUndefined();
  });

  test("argvClass keeps flag names and collapses values", () => {
    expect(argvClass(["/usr/bin/gh", "pr", "view", "123", "--token=secret", "--json", "title"])).toBe("gh pr A --token --json A");
  });

  test("fingerprint ignores numbers and paths, keeps the top frame", () => {
    const a = describeError(Object.assign(new Error("ENOENT /tmp/a/1234 failed"), { stack: "Error: x\n    at poll (/r/src/server.ts:10:5)" }));
    const b = describeError(Object.assign(new Error("ENOENT /tmp/b/99 failed"), { stack: "Error: x\n    at poll (/r/src/server.ts:99:1)" }));
    const c = describeError(Object.assign(new Error("ENOENT /tmp/b/99 failed"), { stack: "Error: x\n    at other (/r/src/server.ts:99:1)" }));
    expect(topFrame(a.stack)).toBe("poll server.ts");
    expect(fingerprint("server", a)).toBe(fingerprint("server", b));
    expect(fingerprint("server", a)).not.toBe(fingerprint("server", c));
    expect(fingerprint("server", a)).not.toBe(fingerprint("sidebar", a));
  });
});
