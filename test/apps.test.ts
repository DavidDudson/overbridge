import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  allocatePort,
  AppStatus,
  closeBrowsers,
  appStatus,
  groupAlive,
  killApp,
  logPath,
  portFree,
  processAlive,
  readRecord,
  startApp,
  stopApp,
  withPort,
} from "../src/apps";
import { EXPLORE_TAB } from "../src/orchestration";
import { resolveCommitted } from "../src/config-read";
import { type AppSpec } from "../src/project-config";
import { withState } from "../src/state";

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;
const started: { ws: string; spec: AppSpec }[] = [];

const dirOf = (ws: string) => join(tmp, ws, "app");

/** Ids that have a record file under the workspace's app folder for `repo`. */
const recordIds = (ws: string, repo: string): string[] => {
  try {
    return readdirSync(join(tmp, ws, ".overbridge", "apps", repo)).filter((f) => f.endsWith(".json")).map((f) => f.slice(0, -".json".length));
  } catch {
    return [];
  }
};

/** A spec through the real config parser (`ob config resolve`), so the fixtures stay valid. */
function spec(yaml: string): AppSpec {
  return resolveCommitted(`apps:\n  - id: srv\n${yaml.replace(/^/gm, "    ")}`, undefined, "overbridge.yml").apps[0]!;
}

/** `n` distinct ports nothing is listening on. */
function freePorts(n: number): number[] {
  const servers = Array.from({ length: n }, () => Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data() {} } }));
  const ports = servers.map((s) => s.port);
  servers.forEach((s) => s.stop(true));

  return ports;
}

function freePort(): number {
  const [port] = freePorts(1);

  if (port === undefined) throw new Error("no free port");

  return port;
}

function freePortPair(): [number, number] {
  const [a, b] = freePorts(2);

  if (a === undefined || b === undefined) throw new Error("no free ports");

  return [a, b];
}

function start(ws: string, s: AppSpec) {
  const record = startApp(ws, "app", s, dirOf(ws));
  started.push({ ws, spec: s });

  return record;
}

const alive = processAlive;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-apps-"));
  process.env.OVERBRIDGE_ROOT = tmp;

  for (const ws of ["ws1", "ws2", "ws3"]) mkdirSync(dirOf(ws), { recursive: true });
  withState((s) => {
    for (const ws of ["ws1", "ws2", "ws3"]) s.workspaces[ws] = { created: "", repos: { app: {} } };
  });
});

afterEach(() => {
  for (const { ws, spec: s } of started.splice(0)) {
    try {
      stopApp(ws, "app", s, dirOf(ws));
    } catch {
      // already stopped
    }
  }

  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("lifecycle", () => {
  test("start records pid and port, logs output, stop removes both", async () => {
    const port = freePort();
    const s = spec(`start: echo up on {port}; exec sleep 300\nports: [${port}]`);
    const record = start("ws1", s);
    expect(record.port).toBe(port);
    expect(alive(record.pid)).toBe(true);
    expect(readRecord("ws1", "app", "srv")?.pid).toBe(record.pid);
    expect(await appStatus("ws1", "app", s)).toBe(AppStatus.Running);

    await Bun.sleep(150);
    expect(readFileSync(logPath("ws1", "app", "srv"), "utf8")).toContain(`up on ${port}`);

    expect(stopApp("ws1", "app", s, dirOf("ws1"))).toBe(true);
    expect(alive(record.pid)).toBe(false);
    expect(readRecord("ws1", "app", "srv")).toBeUndefined();
    expect(await appStatus("ws1", "app", s)).toBe(AppStatus.Stopped);
  });

  test("stop takes down the whole process tree", () => {
    const s = spec("start: sleep 300 & sleep 300 & wait");
    const { pid } = start("ws1", s);
    expect(groupAlive(pid)).toBe(true);
    stopApp("ws1", "app", s, dirOf("ws1"));
    expect(groupAlive(pid)).toBe(false);
  });

  test("a stop command runs in the app dir with the port, then the group is cleaned up", () => {
    const port = freePort();
    const s = spec(`start: exec sleep 300\nstop: echo stopped-{port} > stopped.txt\nports: [${port}]`);
    const { pid } = start("ws1", s);
    stopApp("ws1", "app", s, dirOf("ws1"));
    expect(readFileSync(join(dirOf("ws1"), "stopped.txt"), "utf8").trim()).toBe(`stopped-${port}`);
    expect(alive(pid)).toBe(false);
  });

  test("stopping something that is not running is a no-op", () => {
    expect(stopApp("ws1", "app", spec("start: \"true\""), dirOf("ws1"))).toBe(false);
  });

  test("a crashed app reads as exited", async () => {
    const s = spec("start: exit 3");
    start("ws1", s);
    await Bun.sleep(300);
    expect(await appStatus("ws1", "app", s)).toBe(AppStatus.Exited);
  });

  test("refuses to start twice", () => {
    const s = spec("start: exec sleep 300");
    start("ws1", s);
    expect(() => startApp("ws1", "app", s, dirOf("ws1"))).toThrow("already running in ws1");
  });

  test("a failing prepare stops the start and points at the log", () => {
    const s = spec("prepare: echo nope; exit 1\nstart: exec sleep 300");
    expect(() => startApp("ws1", "app", s, dirOf("ws1"))).toThrow(/prepare failed \(exit 1\)/);
    expect(readRecord("ws1", "app", "srv")).toBeUndefined();
    expect(readFileSync(logPath("ws1", "app", "srv"), "utf8")).toContain("nope");
  });

  test("prepare finishes before start", () => {
    const s = spec("prepare: echo ready > flag.txt\nstart: test -f flag.txt && exec sleep 300");
    const { pid } = start("ws1", s);
    expect(existsSync(join(dirOf("ws1"), "flag.txt"))).toBe(true);
    expect(alive(pid)).toBe(true);
  });
});

describe("killApp", () => {
  test("stops an app from its record alone and frees its port", () => {
    const a = freePort();
    const s = spec(`start: exec sleep 300\nports: [${a}]`);
    const { pid } = start("ws1", s);
    expect(recordIds("ws1", "app")).toEqual(["srv"]);
    expect(killApp("ws1", "app", "srv")).toBe(true);
    expect(alive(pid)).toBe(false);
    expect(recordIds("ws1", "app")).toEqual([]);
    expect(allocatePort(s, "app")).toBe(a);
    expect(killApp("ws1", "app", "srv")).toBe(false);
  });
});

describe("closeBrowsers", () => {
  test("ends the browser group of every repo of the workspace and leaves apps alone", () => {
    const dir = join(tmp, "ws1", ".overbridge", "apps");
    const browser = Bun.spawn({ cmd: ["sleep", "300"], stdio: ["ignore", "ignore", "ignore"], detached: true });
    browser.unref();
    mkdirSync(join(dir, "app"), { recursive: true });
    mkdirSync(join(dir, "docs"), { recursive: true });
    Bun.write(join(dir, "app", "@browser.json"), JSON.stringify({ pid: browser.pid, startedAtMs: 1 }));
    const s = spec("start: exec sleep 300");
    const { pid } = start("ws1", s);

    expect(closeBrowsers("ws1")).toEqual(["app"]);
    expect(alive(browser.pid)).toBe(false);
    expect(alive(pid)).toBe(true);
    expect(recordIds("ws1", "app")).toEqual(["srv"]);
    expect(closeBrowsers("ws1")).toEqual([]);
    expect(closeBrowsers("nowhere")).toEqual([]);
  });
});

describe("ports", () => {
  test("each workspace gets the next port; exhaustion names the holders", () => {
    const [a, b] = freePortPair();
    const s = spec(`start: exec sleep 300\nports: [${a}, ${b}]`);
    expect(start("ws1", s).port).toBe(a);
    expect(start("ws2", s).port).toBe(b);
    expect(() => allocatePort(s, "app")).toThrow(`held by ws1:${a}, ws2:${b}`);
    expect(() => startApp("ws3", "app", s, dirOf("ws3"))).toThrow("no free port for srv");
  });

  test("an app running in the @explore tab holds its port too", () => {
    const [a, b] = freePortPair();
    const s = spec(`start: exec sleep 300\nports: [${a}, ${b}]`);
    mkdirSync(dirOf(EXPLORE_TAB), { recursive: true });
    expect(start(EXPLORE_TAB, s).port).toBe(a);
    expect(start("ws1", s).port).toBe(b);
    expect(() => allocatePort(s, "app")).toThrow(`held by ws1:${b}, ${EXPLORE_TAB}:${a}`);
  });

  test("a port freed by stop is handed out again", () => {
    const a = freePort();
    const s = spec(`start: exec sleep 300\nports: [${a}]`);
    start("ws1", s);
    stopApp("ws1", "app", s, dirOf("ws1"));
    expect(allocatePort(s, "app")).toBe(a);
  });

  test("a port in use by something else is skipped", () => {
    const [a, b] = freePortPair();
    const squatter = Bun.listen({ hostname: "127.0.0.1", port: a, socket: { data() {} } });

    try {
      expect(portFree(a)).toBe(false);
      expect(allocatePort(spec(`start: "true"\nports: [${a}, ${b}]`), "app")).toBe(b);
      expect(() => allocatePort(spec(`start: "true"\nports: [${a}]`), "app")).toThrow("in use by other processes");
    } finally {
      squatter.stop(true);
    }
  });

  test("apps without ports get none", () => {
    expect(allocatePort(spec("start: \"true\""), "app")).toBeUndefined();
  });

  test("withPort fills every placeholder", () => {
    expect(withPort("a {port} b {port}", 8)).toBe("a 8 b 8");
  });
});

describe("ready checks", () => {
  test("http: starting until something answers, then running", async () => {
    const port = freePort();
    const s = spec(`start: exec sleep 300\nready:\n  http: http://127.0.0.1:${port}/`);
    start("ws1", s);
    expect(await appStatus("ws1", "app", s)).toBe(AppStatus.Starting);
    const server = Bun.serve({ hostname: "127.0.0.1", port, fetch: () => new Response("ok") });

    try {
      expect(await appStatus("ws1", "app", s)).toBe(AppStatus.Running);
    } finally {
      server.stop(true);
    }
  });

  test("tcp on the allocated port", async () => {
    const port = freePort();
    const s = spec(`start: exec sleep 300\nports: [${port}]\nready:\n  tcp: "{port}"`);
    start("ws1", s);
    expect(await appStatus("ws1", "app", s)).toBe(AppStatus.Starting);
    const server = Bun.listen({ hostname: "127.0.0.1", port, socket: { data() {} } });

    try {
      expect(await appStatus("ws1", "app", s)).toBe(AppStatus.Running);
    } finally {
      server.stop(true);
    }
  });
});
