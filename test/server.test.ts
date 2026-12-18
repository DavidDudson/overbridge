import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { spawnSpecOf } from "../src/spawn-spec";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { type BatchedPrView, createHandler, type HandlerDeps, sweepTick, type SweepTickDeps, workerFileGone } from "../src/server";
import { staleCandidates } from "../src/merge-sweep";
import { serverRefresh, serverRefreshAll } from "../src/server-client";
import type { ServerStatus } from "../src/server-cmd";
import { withState } from "../src/state";
import { createEvents } from "../src/server-events";
import type { ViewReaders, ViewReply } from "../src/gui-views";
import { GUI_SAMPLES as S } from "./helpers/gui-samples";
import { BUILD_HEADER, call, claimStart, holdTracker, notifyRefresh, pidFile, releaseServerFiles, ServerHold, serverHold, serveStem, socketPath, spawnObd, START_LOCK_MS, startServer, takePidFile, VERSION_HEADER } from "../src/server-net";
import { pidAlive } from "../src/proc";
import type { TopCache } from "../src/top";

const CLI = join(import.meta.dir, "..", "src", "cli.ts");
const saved = { root: process.env.OVERBRIDGE_ROOT, self: process.env.OVERBRIDGE_SELF, name: process.env.OVERBRIDGE_NAME };
let tmp: string;
let meta: string;

beforeEach(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "ob-srv-")));
  meta = join(tmp, ".overbridge");
  mkdirSync(meta, { recursive: true });
  process.env.OVERBRIDGE_ROOT = tmp;
  process.env.OVERBRIDGE_SELF = `${process.execPath} ${CLI}`;
  process.env.OVERBRIDGE_NAME = "";
  writeFileSync(join(meta, "state.json"), JSON.stringify({ version: 1, workspaces: { w1: { created: "", repos: {} }, w2: { created: "", repos: {} } } }));
});

afterEach(() => {
  stopServer();

  for (const [k, v] of [["OVERBRIDGE_ROOT", saved.root], ["OVERBRIDGE_SELF", saved.self], ["OVERBRIDGE_NAME", saved.name]] as const) {
    v === undefined ? delete process.env[k] : (process.env[k] = v);
  }

  rmSync(tmp, { recursive: true, force: true });
});

const pidOf = (): number | undefined => {
  try {
    return Number(readFileSync(join(meta, "server.pid"), "utf8"));
  } catch {
    return undefined;
  }
};

function stopServer() {
  const pid = pidOf();

  if (pid) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {
      // already gone
    }
  }
}

/** An `ob` that answers `top refresh --ws <ws>` by writing an empty cache, as the native refresh does. */
const fakeOb = () => {
  const file = join(tmpdir(), `fake-ob-${process.pid}`);
  writeFileSync(file, '#!/bin/sh\nmkdir -p "$OVERBRIDGE_ROOT/.overbridge/top"\nprintf \'{"links":[],"at":%s000}\\n\' "$(date +%s)" > "$OVERBRIDGE_ROOT/.overbridge/top/$4.json"\n', { mode: 0o755 });

  return file;
};

const spawnServer = () => Bun.spawn({ cmd: [process.execPath, CLI, "serve"], env: { ...process.env, OVERBRIDGE_BUILD_TIME: "1000", OVERBRIDGE_OB: fakeOb() }, stdout: "ignore", stderr: "ignore" });

async function until(ok: () => boolean | Promise<boolean>, ms = 5_000) {
  const end = Date.now() + ms;

  while (Date.now() < end) {
    if (await ok()) return;
    await Bun.sleep(25);
  }

  throw new Error("timed out");
}

const cacheOf = (at = 1): TopCache => ({ links: [], prsOpen: false, at });

function handlerDeps(over: Partial<HandlerDeps> = {}) {
  const refreshed: string[] = [];
  let mismatches = 0;

  const deps: HandlerDeps = {
    refreshTop: async (ws) => {
      refreshed.push(ws);
      await Bun.sleep(5);

      return cacheOf();
    },
    refreshPerf: async () => 0,
    workspaceExists: (ws) => ws === "w1" || ws === "w2",
    cacheFileAt: () => Date.now(),
    version: "v1",
    onVersionMismatch: () => {
      mismatches++;
    },
    ...over,
  };

  return { deps, refreshed, mismatches: () => mismatches };
}

const fakeViews: ViewReaders = {
  state: () => ({ version: 1, workspaces: { w1: { created: "2026-01-01T00:00:00.000Z", repos: {} }, w2: { created: "2026-01-01T00:00:00.000Z", repos: {} } } }),
  stats: () => ({ at: 0, idleDays: 7, idle: [], findings: S.findings }),
  review: () => [],
};

const post = (h: ReturnType<typeof createHandler>, path: string, headers: Record<string, string> = {}) => h.handle(new Request(`http://x${path}`, { method: "POST", headers }));

describe("routes", () => {
  test("the panel, the hook and the sweep on one workspace inside a window cause one refresh", async () => {
    const { deps, refreshed } = handlerDeps();
    const h = createHandler(deps);
    const [panel, hook, sweep] = await Promise.all([post(h, "/refresh/top/w1"), post(h, "/refresh/top/w1?async=1"), post(h, "/refresh/top/w1")]);
    expect([panel.status, hook.status, sweep.status]).toEqual([200, 202, 200]);
    expect(await post(h, "/refresh/top/w1").then((r) => r.json())).toMatchObject({ served: "hit" });
    expect(refreshed).toEqual(["w1"]);
  });

  test("other workspaces refresh separately; force skips the ttl", async () => {
    const { deps, refreshed } = handlerDeps();
    let t = 0;
    const h = createHandler({ ...deps, now: () => t });
    await post(h, "/refresh/top/w1");
    await post(h, "/refresh/top/w2");
    t += 6_000;
    await post(h, "/refresh/top/w1?force=1");
    expect(refreshed).toEqual(["w1", "w2", "w1"]);
  });

  test("an unknown or malformed workspace is a 404", async () => {
    const h = createHandler(handlerDeps().deps);
    expect((await post(h, "/refresh/top/nope")).status).toBe(404);
    expect((await post(h, "/refresh/top/..%2Fx")).status).toBe(404);
    expect((await h.handle(new Request("http://x/other"))).status).toBe(404);
  });

  test("a failed refresh with nothing cached is a 502", async () => {
    const h = createHandler(
      handlerDeps({
        refreshTop: async () => {
          throw new Error("gh down");
        },
      }).deps,
    );

    const r = await post(h, "/refresh/top/w1");
    expect(r.status).toBe(502);
    expect(await r.json()).toEqual({ error: "gh down" });
  });

  test("status reports counters", async () => {
    const h = createHandler(handlerDeps().deps);
    await post(h, "/refresh/top/w1");
    await post(h, "/refresh/top/w1");
    const s: ServerStatus = JSON.parse(await (await h.handle(new Request("http://x/status"))).text());
    expect(s).toMatchObject({ version: "v1", hits: 1, misses: 1, fetches: 1, inFlight: 0, draining: false });
  });

});

describe("routes version handshake", () => {
  test("a client of a newer build gets a 409 and the server is told to go", async () => {
    const { deps, mismatches } = handlerDeps({ buildTime: 1_000 });
    const h = createHandler(deps);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v1" })).status).toBe(200);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v2", [BUILD_HEADER]: "1001" })).status).toBe(409);
    expect(mismatches()).toBe(1);
  });

  test("a client of an older or the same build, or one with no build time, gets a 409 and the server stays", async () => {
    const { deps, mismatches } = handlerDeps({ buildTime: 1_000 });
    const h = createHandler(deps);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v2", [BUILD_HEADER]: "999" })).status).toBe(409);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v2", [BUILD_HEADER]: "1000" })).status).toBe(409);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v2" })).status).toBe(409);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v2", [BUILD_HEADER]: "soon" })).status).toBe(409);
    expect(mismatches()).toBe(0);
  });

  test("a server with no build time is never replaced, even by a client of a newer build", async () => {
    const { deps, mismatches } = handlerDeps();
    const h = createHandler(deps);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v2", [BUILD_HEADER]: "1001" })).status).toBe(409);
    expect(mismatches()).toBe(0);
  });

  test("a client of a newer release replaces a server with no build time, as a pnpm install has", async () => {
    const { deps, mismatches } = handlerDeps({ version: "v1.49.0" });
    const h = createHandler(deps);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v1.54.0" })).status).toBe(409);
    expect(mismatches()).toBe(1);
  });

  test("a client of an older release, a rev or a dev build does not replace a release server", async () => {
    const { deps, mismatches } = handlerDeps({ version: "v1.54.0" });
    const h = createHandler(deps);

    for (const version of ["v1.49.0", "3870b2a", "dev"]) {
      expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: version })).status).toBe(409);
    }

    expect(mismatches()).toBe(0);
  });

});

describe("routes drain and refresh", () => {
  test("a server whose code an upgrade removed answers 503 and goes, whoever calls", async () => {
    const { deps, refreshed, mismatches } = handlerDeps({ workerFileGone: () => true });
    const h = createHandler(deps);
    const r = await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v1" });
    expect(r.status).toBe(503);
    expect(refreshed).toEqual([]);
    expect(mismatches()).toBe(1);
  });

  test("a server whose code is gone reports and drains once, however many calls arrive", async () => {
    const { deps, mismatches } = handlerDeps({ workerFileGone: () => true });
    const h = createHandler(deps);
    expect((await post(h, "/refresh/top/w1")).status).toBe(503);
    expect((await post(h, "/refresh/top/w1")).status).toBe(503);
    expect(mismatches()).toBe(1);
  });

  test("drain shows on /status, so a shutdown that waits on running work is visible", async () => {
    const { deps } = handlerDeps({});
    const h = createHandler(deps);
    const before: unknown = await (await h.handle(new Request("http://x/status"))).json();
    expect(before).toMatchObject({ draining: false });
    h.drain();
    const after: unknown = await (await h.handle(new Request("http://x/status"))).json();
    expect(after).toMatchObject({ draining: true });
  });

  test("a server whose code is still there serves as usual", async () => {
    const { deps, mismatches } = handlerDeps({ workerFileGone: () => false });
    expect((await post(createHandler(deps), "/refresh/top/w1")).status).toBe(200);
    expect(mismatches()).toBe(0);
  });

  test("a server whose code is gone still answers /status and does not drain on it", async () => {
    const { deps, mismatches } = handlerDeps({ workerFileGone: () => true });
    const r = await createHandler(deps).handle(new Request("http://x/status"));
    expect(r.status).toBe(200);
    expect(mismatches()).toBe(0);
  });

  test("the real refresh worker file is found, and a deleted one reads as gone", () => {
    expect(workerFileGone()).toBe(false);
    const dir = mkdtempSync(join(tmpdir(), "ob-worker-"));
    const worker = join(dir, "server-worker.ts");

    try {
      writeFileSync(worker, "");
      expect(workerFileGone(pathToFileURL(worker))).toBe(false);
      rmSync(worker);
      expect(workerFileGone(pathToFileURL(worker))).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("a client started after the server does not replace it unless its build is newer", async () => {
    const { deps, mismatches } = handlerDeps({ buildTime: 1_000 });
    const h = createHandler(deps);
    expect((await post(h, "/refresh/top/w1", { [VERSION_HEADER]: "v2", "x-overbridge-client-start": String(Date.now() + 1_000) })).status).toBe(409);
    expect(mismatches()).toBe(0);
  });

  test("a cache file older than the ttl is refreshed though the entry is young, once for concurrent callers", async () => {
    const { deps, refreshed } = handlerDeps({ cacheFileAt: () => 0 });
    const h = createHandler(deps);
    await Promise.all([post(h, "/refresh/top/w1"), post(h, "/refresh/top/w1?async=1"), post(h, "/refresh/top/w1")]);
    expect(refreshed).toEqual(["w1"]);
    await post(h, "/refresh/top/w1");
    expect(refreshed).toEqual(["w1", "w1"]);
  });

  test("a failed refresh is logged, also when it runs behind an async reply", async () => {
    const logged: string[] = [];

    const h = createHandler(
      handlerDeps({
        log: (m) => logged.push(m),
        refreshTop: async () => {
          throw new Error("gh down");
        },
      }).deps,
    );

    expect((await post(h, "/refresh/top/w1?async=1")).status).toBe(202);
    await Bun.sleep(5);
    expect(logged).toEqual(["top:w1: gh down"]);
  });

  test("a malformed percent escape is a 400", async () => {
    const h = createHandler(handlerDeps().deps);
    expect((await post(h, "/refresh/top/%zz")).status).toBe(400);
  });
});

describe("sweepTick", () => {
  const tickDeps = (o: { exiting?: boolean; gone?: boolean; hold?: ServerHold }) => {
    const logged: string[] = [];
    const calls = { shutdown: 0, tick: 0, logged };

    const deps: SweepTickDeps = {
      exiting: () => o.exiting ?? false,
      workerFileGone: () => o.gone ?? false,
      hold: () => o.hold ?? ServerHold.Held,
      shutdown: () => void calls.shutdown++,
      tick: () => void calls.tick++,
      log: (line) => void calls.logged.push(line),
    };

    return { deps, calls };
  };

  test("a server already exiting neither sweeps nor shuts down again", () => {
    const { deps, calls } = tickDeps({ exiting: true, gone: true });
    sweepTick(deps);
    expect(calls).toEqual({ shutdown: 0, tick: 0, logged: [] });
  });

  test("a server whose worker file is gone shuts down instead of sweeping", () => {
    const { deps, calls } = tickDeps({ gone: true });
    sweepTick(deps);
    expect(calls.shutdown).toBe(1);
    expect(calls.tick).toBe(0);
    expect(calls.logged).toHaveLength(1);
  });

  test.each([ServerHold.PidTaken, ServerHold.SocketReplaced])("a server that lost its files (%s) shuts down instead of sweeping", (hold) => {
    const { deps, calls } = tickDeps({ hold });
    sweepTick(deps);
    expect(calls.shutdown).toBe(1);
    expect(calls.tick).toBe(0);
    expect(calls.logged[0]).toContain("exiting");
  });

  test("a server whose worker file is there sweeps", () => {
    const { deps, calls } = tickDeps({});
    sweepTick(deps);
    expect(calls).toEqual({ shutdown: 0, tick: 1, logged: [] });
  });
});

describe("serverHold", () => {
  test("holds while the pid file names it and the socket is the one it bound", () => {
    expect(serverHold({ pidInFile: 7, pid: 7, socketInode: 3, boundInode: 3 })).toBe(ServerHold.Held);
  });

  test("a pid file naming another server, or none, is lost", () => {
    expect(serverHold({ pidInFile: 8, pid: 7, socketInode: 3, boundInode: 3 })).toBe(ServerHold.PidTaken);
    expect(serverHold({ pidInFile: undefined, pid: 7, socketInode: 3, boundInode: 3 })).toBe(ServerHold.PidTaken);
  });

  test("a socket replaced or removed under it is lost", () => {
    expect(serverHold({ pidInFile: 7, pid: 7, socketInode: 4, boundInode: 3 })).toBe(ServerHold.SocketReplaced);
    expect(serverHold({ pidInFile: 7, pid: 7, socketInode: undefined, boundInode: 3 })).toBe(ServerHold.SocketReplaced);
  });
});

describe("holdTracker", () => {
  test("reports a loss only on the second reading in a row", () => {
    const readings = [ServerHold.PidTaken, ServerHold.Held, ServerHold.PidTaken, ServerHold.SocketReplaced];
    const hold = holdTracker(() => readings.shift() ?? ServerHold.Held);
    expect([hold(), hold(), hold(), hold()]).toEqual([ServerHold.Held, ServerHold.Held, ServerHold.Held, ServerHold.SocketReplaced]);
  });
});

describe("releaseServerFiles", () => {
  test("removes the socket and pid file only while they are still this server's", () => {
    const dir = mkdtempSync(join(tmpdir(), "release-"));
    const sock = join(dir, "server.sock");
    const pid = join(dir, "server.pid");
    writeFileSync(sock, "");
    writeFileSync(pid, "7");
    const boundInode = statSync(sock).ino;

    // another start replaced both: they stay. The new socket is written beside the old one first, since Linux can give a new
    // file the inode of one deleted a moment ago.
    writeFileSync(`${sock}.new`, "");
    renameSync(`${sock}.new`, sock);
    writeFileSync(pid, "8");
    releaseServerFiles({ sock, pidFile: pid, boundInode, pid: 7 });
    expect([existsSync(sock), existsSync(pid)]).toEqual([true, true]);

    releaseServerFiles({ sock, pidFile: pid, boundInode: statSync(sock).ino, pid: 8 });
    expect([existsSync(sock), existsSync(pid)]).toEqual([false, false]);
  });
});

describe("socket path", () => {
  test("sits in the meta dir, or under the runtime dir when the root is too deep", () => {
    expect(socketPath("/r")).toBe("/r/.overbridge/server.sock");
    const deep = socketPath(`/${"d".repeat(120)}`);
    expect(deep.length).toBeLessThan(104);
    expect(deep).toMatch(/overbridge-\d+-[0-9a-f]{12}\.sock$/);
  });
});

describe("server files behind obd", () => {
  test("a stem names the socket and pid file, and a deep root keeps the stem in the short name", () => {
    expect(socketPath("/r", "server-ts")).toBe("/r/.overbridge/server-ts.sock");
    expect(pidFile("server-ts")).toMatch(/\/\.overbridge\/server-ts\.pid$/);
    const deep = socketPath(`/${"d".repeat(120)}`, "server-ts");
    expect(deep).toMatch(/overbridge-\d+-[0-9a-f]{12}-server-ts\.sock$/);
    expect(socketPath(`/${"d".repeat(120)}`)).toMatch(/overbridge-\d+-[0-9a-f]{12}\.sock$/);
  });

  test("the server serves under server-ts only when obd is installed", () => {
    const saved = { bin: process.env.OVERBRIDGE_OBD_BIN };

    try {
      process.env.OVERBRIDGE_OBD_BIN = "/bin/obd";
      expect(serveStem()).toBe("server-ts");
      process.env.OVERBRIDGE_OBD_BIN = "";
      // no obd on the PATH either: the TS server stays on server.sock
      const path = process.env.PATH;
      process.env.PATH = "";

      try {
        expect(serveStem()).toBe("server");
      } finally {
        if (path === undefined) delete process.env.PATH;
        else process.env.PATH = path;
      }
    } finally {
      for (const [k, v] of [["OVERBRIDGE_OBD_BIN", saved.bin]] as const) {
        if (v === undefined) delete process.env[k];
        else process.env[k] = v;
      }
    }
  });

  test("obd is started with the argv its command line parses: both stems, then the TS server's own start command", () => {
    const started: string[][] = [];
    const envs: Array<Record<string, string> | undefined> = [];
    const saved = { v: process.env.OVERBRIDGE_VERSION, b: process.env.OVERBRIDGE_BUILD_TIME };
    process.env.OVERBRIDGE_VERSION = "v9.9.9";
    process.env.OVERBRIDGE_BUILD_TIME = "1763200000";

    try {
      spawnObd("/bin/obd", ["/bin/bun", "/x/cli.ts"], (cmd, env) => {
        started.push(cmd);
        envs.push(env);
      });
    } finally {
      for (const [k, v] of [["OVERBRIDGE_VERSION", saved.v], ["OVERBRIDGE_BUILD_TIME", saved.b]] as const) {
        if (v === undefined) delete process.env[k];
        else process.env[k] = v;
      }
    }

    expect(started).toEqual([
      ["/bin/obd", "--stem", "server", "--upstream-stem", "server-ts", "--own-pass", "usage", "--own-pass", "reap", "--own-pass", "reclaim", "--own-pass", "priority", "--upstream-arg", "/bin/bun", "--upstream-arg", "/x/cli.ts", "--upstream-arg", "serve", "--watch-arg", "/bin/bun", "--watch-arg", "/x/cli.ts", "serve"],
    ]);
    expect(envs).toEqual([{ OVERBRIDGE_VERSION: "v9.9.9", OVERBRIDGE_BUILD_TIME: "1763200000" }]);
  });

  test("every published key reaches onPublish, so obd can fan it out", () => {
    const seen: string[] = [];
    const events = createEvents((k) => seen.push(k));
    events.publish("top:w1");
    events.publish("perf");
    expect(seen).toEqual(["top:w1", "perf"]);
  });
});

describe("pid file", () => {
  test("a live holder keeps it; a dead one's is replaced", () => {
    const file = join(tmp, "p.pid");
    expect(takePidFile(file, () => true, 100)).toBe(true);
    expect(takePidFile(file, () => true, 200)).toBe(false);
    expect(readFileSync(file, "utf8")).toBe("100");
    expect(takePidFile(file, () => false, 200)).toBe(true);
    expect(readFileSync(file, "utf8")).toBe("200");
  });

  test("an empty file is a server still writing its pid, not a dead one", () => {
    const file = join(tmp, "p.pid");
    writeFileSync(file, "");
    expect(takePidFile(file, () => false, 200)).toBe(false);
    const old = Date.now() / 1000 - 60;
    utimesSync(file, old, old);
    expect(takePidFile(file, () => false, 200)).toBe(true);
  });
});

describe("start throttle", () => {
  test("a start is attempted once per window", () => {
    const spawned: string[][] = [];
    expect(startServer((c) => spawned.push(c), 1_000_000)).toBe(true);
    expect(startServer((c) => spawned.push(c), 1_000_000 + START_LOCK_MS - 1)).toBe(false);
    expect(spawned).toHaveLength(1);
    expect(spawned[0]!.at(-1)).toBe("serve");
    expect(claimStart(Date.now() + START_LOCK_MS * 2)).toBe(true);
  });
});

describe("server stopped: callers fall back", () => {
  test("nothing listening resolves undefined or false, fast, without starting one", async () => {
    const began = Date.now();
    expect(await call("GET", "/status", { timeoutMs: 500 })).toBeUndefined();
    expect(await serverRefresh("w1", { start: false })).toBeUndefined();
    expect(await notifyRefresh("w1", { start: false })).toBe(false);
    expect(await serverRefreshAll(["w1", "w2"], { start: false })).toEqual(["w1", "w2"]);
    expect(Date.now() - began).toBeLessThan(2_000);
  });

  test("OVERBRIDGE_NO_SERVER keeps every caller on its own path and starts nothing", async () => {
    const stub = Bun.serve({ unix: socketPath(), fetch: () => Response.json({ ws: "w1", served: "fresh" }) });

    try {
      expect(await serverRefresh("w1", { start: false })).toMatchObject({ served: "fresh" });
      process.env.OVERBRIDGE_NO_SERVER = "1";
      expect(await serverRefresh("w1", { start: false })).toBeUndefined();
      expect(await notifyRefresh("w1", { start: false })).toBe(false);
      expect(startServer(() => expect.unreachable("started a server"))).toBe(false);
    } finally {
      delete process.env.OVERBRIDGE_NO_SERVER;
      await stub.stop(true);
    }
  });

  test("a stale socket file answers like no server", async () => {
    writeFileSync(socketPath(), "");
    expect(await serverRefresh("w1", { start: false })).toBeUndefined();
  });

});

describe("client replies", () => {
  let stub: ReturnType<typeof Bun.serve>;
  let status = 200;
  let body = "{}";
  const seen: string[] = [];
  beforeEach(() => {
    status = 200;
    body = "{}";
    seen.length = 0;
    stub = Bun.serve({
      unix: socketPath(),
      fetch: (req) => {
        seen.push(new URL(req.url).pathname + new URL(req.url).search);

        return new Response(body, { status });
      },
    });
  });
  afterEach(async () => {
    await stub.stop(true);
  });

  test("serverRefresh takes a 200, and a 502 as a failed refresh; any other reply sends the caller to its own path", async () => {
    body = JSON.stringify({ ws: "w1", served: "fresh" });
    expect(await serverRefresh("w1", { start: false })).toEqual({ ws: "w1", served: "fresh" });
    status = 502;
    body = JSON.stringify({ error: "gh down" });
    expect(await serverRefresh("w1", { start: false })).toMatchObject({ error: "gh down" });

    for (const s of [404, 409, 500]) {
      status = s;
      expect(await serverRefresh("w1", { start: false })).toBeUndefined();
    }

    status = 200;
    body = "not json";
    expect(await serverRefresh("w1", { start: false })).toBeUndefined();
  });

  test("force is sent as ?force=1 and only then", async () => {
    body = JSON.stringify({ ws: "w1", served: "fresh" });
    await serverRefresh("w1", { start: false });
    await serverRefresh("w1", { force: true, start: false });
    expect(seen).toEqual(["/refresh/top/w1", "/refresh/top/w1?force=1"]);
  });

  test("the hook's notify counts only an accepted request: a version refusal sends it to its own refresh", async () => {
    status = 202;
    expect(await notifyRefresh("w1", { start: false })).toBe(true);
    expect(seen).toEqual(["/refresh/top/w1?async=1"]);

    for (const s of [404, 409, 500]) {
      status = s;
      expect(await notifyRefresh("w1", { start: false })).toBe(false);
    }
  });

  test("serverRefreshAll names the workspaces the server could not take", async () => {
    body = JSON.stringify({ ws: "x", served: "fresh" });
    expect(await serverRefreshAll(["w1", "w2"], { start: false })).toEqual([]);
    status = 409;
    expect(await serverRefreshAll(["w1", "w2"], { start: false })).toEqual(["w1", "w2"]);
  });
});

describe("sweep candidates", () => {
  test("stale ones are the workspaces whose claims all have PRs and whose cache is a sweep interval old", () => {
    const claim = { branch: "b", pr: 1 };
    withState((s) => {
      s.workspaces = {
        fresh: { created: "", repos: { app: claim } },
        edge: { created: "", repos: { app: claim } },
        old: { created: "", repos: { app: claim } },
        nocache: { created: "", repos: { app: claim } },
        nopr: { created: "", repos: { app: { branch: "b" } } },
      };
    });
    const now = 10_000_000;
    mkdirSync(join(meta, "top"), { recursive: true });

    for (const [ws, at] of [["fresh", now - 1_000], ["edge", now - 60_000], ["old", now - 600_000]] as const) {
      writeFileSync(join(meta, "top", `${ws}.json`), JSON.stringify({ links: [], at }));
    }

    expect(staleCandidates(now).sort()).toEqual(["edge", "nocache", "old"]);
  });
});

describe("real server", () => {
  test("serves a refresh on its socket, writes the cache file, and a second start exits", async () => {
    const first = spawnServer();
    await until(() => existsSync(socketPath()));
    const r = await serverRefresh("w1", { start: false });
    expect(r).toMatchObject({ ws: "w1", served: "fresh" });
    expect(existsSync(join(meta, "top", "w1.json"))).toBe(true);
    expect(await serverRefresh("w1", { start: false })).toMatchObject({ served: "hit" });
    const status = JSON.parse((await call("GET", "/status", { timeoutMs: 2_000 }))!.body);
    expect(status).toMatchObject({ fetches: 1, hits: 1, misses: 1, pid: first.pid });
    expect((await Bun.file(socketPath()).stat()).mode & 0o777).toBe(0o600);

    const second = spawnServer();
    expect(await second.exited).toBe(0);
    expect(pidOf()).toBe(first.pid);
    expect(pidAlive(first.pid)).toBe(true);
    expect(await serverRefresh("w2", { start: false })).toMatchObject({ ws: "w2" });
  });

  test("a stale socket and pid file from a crash are replaced", async () => {
    writeFileSync(socketPath(), "");
    writeFileSync(join(meta, "server.pid"), "999999999");
    spawnServer();
    await until(async () => (await serverRefresh("w1", { start: false })) !== undefined);
    expect(pidOf()).not.toBe(999999999);
  });

  test("only a client of a newer build makes the server exit; the next call finds none", async () => {
    const s = spawnServer();
    await until(() => existsSync(socketPath()));
    const older = await call("POST", "/refresh/top/w1", { timeoutMs: 5_000, version: "other", buildTime: 1 });
    expect(older?.status).toBe(409);
    const unversioned = await call("POST", "/refresh/top/w1", { timeoutMs: 5_000, version: "other", buildTime: undefined, startedAtMs: Date.now() + 10_000 });
    expect(unversioned?.status).toBe(409);
    expect(pidAlive(s.pid)).toBe(true);
    const r = await call("POST", "/refresh/top/w1", { timeoutMs: 5_000, version: "other", buildTime: 1_001 });
    expect(r?.status).toBe(409);
    expect(await s.exited).toBe(0);
    expect(existsSync(socketPath())).toBe(false);
    expect(await serverRefresh("w1", { start: false })).toBeUndefined();
  });
});

describe("PR list and PR checks routes", () => {
  test("callers of one list inside the TTL share a read; force reads again; the other list reads apart", async () => {
    const reads: string[] = [];
    let t = 0;

    const { deps } = handlerDeps({
      refreshPrList: async (kind, force) => {
        reads.push(`${kind}${force ? "!" : ""}`);

        return t;
      },
      now: () => t,
    });

    const h = createHandler(deps);
    const [a, b] = await Promise.all([post(h, "/refresh/prlist/prs"), post(h, "/refresh/prlist/prs")]);
    expect([a.status, b.status]).toEqual([200, 200]);
    await post(h, "/refresh/prlist/reviews");
    t += 1_000;
    expect(await post(h, "/refresh/prlist/prs?force=1").then((r) => r.json())).toMatchObject({ served: "fresh" });
    expect(reads).toEqual(["prs", "reviews", "prs!"]);
    expect((await post(h, "/refresh/prlist/other")).status).toBe(404);
  });

  test("a list read that fails with nothing held is a 502 with the reason", async () => {
    const { deps } = handlerDeps({
      refreshPrList: async () => {
        throw new Error("GitHub rate limit reached");
      },
    });

    const r = await post(createHandler(deps), "/refresh/prlist/reviews");
    expect(r.status).toBe(502);
    expect(await r.json()).toEqual({ error: "GitHub rate limit reached" });
  });

  test("gh/read runs one request, refuses a bad body, answers 502 when the read fails; gh/invalidate drops by workspace", async () => {
    const seen: unknown[] = [];
    const dropped: unknown[] = [];

    const { deps } = handlerDeps({
      ghRead: async (req) => {
        seen.push(req);

        if (req.op === "search") throw new Error("down");

        return { items: {} };
      },
      ghInvalidate: (o) => {
        dropped.push(o);

        return 2;
      },
    });

    const h = createHandler(deps);
    const post = (path: string, body = "") => h.handle(new Request(`http://x${path}`, { method: "POST", body }));
    const ok = await post("/gh/read", JSON.stringify({ op: "items", repo: "o/r", numbers: [1, 2, 3], need: "meta" }));

    expect(ok.status).toBe(200);
    expect(seen.length).toBe(1);
    expect((await post("/gh/read", "not json")).status).toBe(400);
    expect((await post("/gh/read", JSON.stringify({ op: "items", repo: "bad", numbers: [1], need: "meta" }))).status).toBe(400);
    expect((await post("/gh/read", JSON.stringify({ op: "search", query: "x", limit: 3 }))).status).toBe(502);
    expect(await post("/gh/invalidate?ws=w1&numbers=4,5,x").then((r) => r.json())).toEqual({ touched: 2 });
    expect(dropped).toEqual([{ ws: "w1", numbers: [4, 5] }]);
    expect((await post("/gh/invalidate?repo=nope")).status).toBe(400);
  });

});

describe("watch and pr-checks routes", () => {
  test("watch/wake calls the wake dep once and is a 404 without it; watch/expire answers ok", async () => {
    let woke = 0;
    const { deps } = handlerDeps({ watchWake: () => void woke++ });
    const h = createHandler(deps);
    const post = (path: string) => h.handle(new Request(`http://x${path}`, { method: "POST" }));

    expect(await post("/watch/wake").then((r) => r.json())).toEqual({ ok: true });
    expect(woke).toBe(1);
    expect(await post("/watch/expire").then((r) => r.json())).toEqual({ ok: true });
    expect(woke).toBe(1);
    expect((await createHandler(handlerDeps().deps).handle(new Request("http://x/watch/wake", { method: "POST" }))).status).toBe(404);
    expect((await h.handle(new Request("http://x/watch/wake"))).status).toBe(404);
  });

  test("gh/read answers 404 when the server has no gh reader", async () => {
    const { deps } = handlerDeps();
    const r = await createHandler(deps).handle(new Request("http://x/gh/read", { method: "POST", body: "{}" }));

    expect(r.status).toBe(404);
  });

  test("pr-checks serves the batch's view, null for a gone PR, nothing for one cut short", async () => {
    const served = (pr: number): BatchedPrView => {
      if (pr === 1) return { view: { url: "u", state: "OPEN" } };

      if (pr === 2) return { view: null };

      if (pr === 3) return { view: undefined, error: "stale" };
      throw new Error("down");
    };

    const heads: (string | undefined)[] = [];

    const { deps } = handlerDeps({
      prView: async (_repo, pr, head) => {
        heads.push(head);

        return served(pr);
      },
    });

    const h = createHandler(deps);
    const get = (q: string) => h.handle(new Request(`http://x/pr-checks?${q}`));
    expect(await get("repo=o/r&pr=1").then((r) => r.json())).toEqual({ view: { url: "u", state: "OPEN" } });
    expect(await get("repo=o/r&pr=2").then((r) => r.json())).toEqual({ view: null });
    expect(await get("repo=o/r&pr=3").then((r) => r.json())).toEqual({ error: "stale" });
    expect((await get("repo=o/r&pr=4")).status).toBe(502);
    expect((await get("repo=o&pr=1")).status).toBe(400);
    expect((await get("repo=o/r&pr=x")).status).toBe(400);
    expect((await get("repo=o/r&pr=1&head=nope")).status).toBe(400);
    await get(`repo=o/r&pr=1&head=${"a".repeat(40)}`);
    expect(heads.at(-1)).toBe("a".repeat(40));
  });
});

describe("GUI views", () => {
  const get = (h: ReturnType<typeof createHandler>, path: string) => h.handle(new Request(`http://x${path}`));

  const asked: string[] = [];

  const obView = async (path: string): Promise<ViewReply> => {
    asked.push(path);

    if (path === "top/w9") return { status: 404, body: { error: "no workspace w9" } };

    if (path === "worklist") throw new Error("ob view worklist failed");

    return { status: 200, body: { path } };
  };

  test("a view Rust builds is asked of ob view and passed through", async () => {
    const h = createHandler(handlerDeps({ obView }).deps);
    const res = await get(h, "/view/top/w1");

    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ path: "top/w1" });
    expect(asked).toEqual(["top/w1"]);
  });

  test("ob view saying no is a 404 and a failed ob view is a 502", async () => {
    const h = createHandler(handlerDeps({ obView }).deps);

    expect((await get(h, "/view/top/w9")).status).toBe(404);
    expect((await get(h, "/view/worklist")).status).toBe(502);
  });

  test("stats and review are built here, an unknown view is a 404 and ob view is not asked", async () => {
    const before = asked.length;
    const h = createHandler(handlerDeps({ views: fakeViews, obView }).deps);

    expect((await get(h, "/view/review")).status).toBe(200);
    expect(await (await get(h, "/view/stats")).json()).toMatchObject({ idleDays: 7 });
    expect((await get(h, "/view/nothing")).status).toBe(404);
    expect(asked.length).toBe(before);
  });

  test("without readers or ob view the route is a 404", async () => {
    expect((await get(createHandler(handlerDeps().deps), "/view/sidebar")).status).toBe(404);
    expect((await get(createHandler(handlerDeps().deps), "/view/review")).status).toBe(404);
  });

  test("GET /ws/<ws>/spawn/agent is the spawn spec as JSON", async () => {
    const spec = { argv: ["claude", "--name", "w1"], env: { OVERBRIDGE_NAME: "w1" }, cwd: "/r/w1" };
    const asked: string[] = [];

    const h = createHandler(
      handlerDeps({
        agentSpawn: async (ws) => {
          asked.push(ws);

          return spec;
        },
      }).deps,
    );

    const res = await get(h, "/ws/w1/spawn/agent");

    expect(res.status).toBe(200);
    expect(await res.json()).toEqual(spec);
    expect(asked).toEqual(["w1"]);
  });

  test("the spawn spec is the launch command, folder and environment, copied", () => {
    const inv = { cmd: ["claude", "--name", "w1"], cwd: "/r/w1", env: { OVERBRIDGE_NAME: "w1" } };
    const spec = spawnSpecOf(inv);

    expect(spec).toEqual({ argv: ["claude", "--name", "w1"], env: { OVERBRIDGE_NAME: "w1" }, cwd: "/r/w1" });
    spec.argv.push("--extra");
    expect(inv.cmd).toEqual(["claude", "--name", "w1"]);
  });

  test("a spawn spec for an unknown workspace is a 404, a failed launch a 502, and no reader a 404", async () => {
    const spec = { argv: [], env: {}, cwd: "/" };
    const ok = createHandler(handlerDeps({ agentSpawn: async () => spec }).deps);
    const broken = createHandler(handlerDeps({ agentSpawn: async () => { throw new Error("no folder"); } }).deps);

    expect((await get(ok, "/ws/w9/spawn/agent")).status).toBe(404);
    expect((await get(ok, "/ws/bad%20name/spawn/agent")).status).toBe(404);
    expect((await get(ok, "/ws/%ZZ/spawn/agent")).status).toBe(400);
    expect((await get(broken, "/ws/w1/spawn/agent")).status).toBe(502);
    expect((await get(createHandler(handlerDeps().deps), "/ws/w1/spawn/agent")).status).toBe(404);
  });

  test("an event stream opens with the schema version, then the connected comment", async () => {
    const h = createHandler(handlerDeps().deps);
    const res = await get(h, "/events");
    const reader = res.body!.getReader();
    const text = new TextDecoder().decode((await reader.read()).value) + new TextDecoder().decode((await reader.read()).value);

    expect(text).toBe(`event: hello\ndata: {"schemaVersion":1}\n\n: connected\n\n`);
    await reader.cancel();
  });

  test("a list refresh names its prs view too", async () => {
    const seen: string[] = [];
    const h = createHandler(handlerDeps({ refreshPrList: async () => 0, onPublish: (k) => void seen.push(k) }).deps);

    await post(h, "/refresh/prlist/prs");
    await post(h, "/refresh/prlist/reviews");
    expect(seen).toEqual(["prlist:prs", "prs:prs", "prlist:reviews", "prs:reviews"]);
  });

  test("a perf refresh names the stats view too", async () => {
    const seen: string[] = [];
    const h = createHandler(handlerDeps({ onPublish: (k) => void seen.push(k) }).deps);

    await post(h, "/refresh/perf");
    expect(seen).toEqual(["perf", "stats"]);
  });
});
