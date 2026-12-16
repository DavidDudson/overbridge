import { createHash } from "node:crypto";
import { closeSync, mkdirSync, openSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { root, selfCommand } from "./paths";
import { overbridgeBuildTime, overbridgeVersion } from "./version";

/**
 * The client half of the server, on node builtins only: the agent hook imports it, and the hook runs on every tool
 * call. `server-client.ts` builds the richer calls (refresh and wait for the cache) on top.
 */

/** sockaddr_un holds 104 bytes on macOS (108 on Linux); stay under the smaller. */
const SOCKET_PATH_MAX = 104;

/** A client starts the server at most this often. */
export const START_LOCK_MS = 30_000;
export const VERSION_HEADER = "x-overbridge-version";

/** When the calling process started (ms since epoch). Servers of older builds used it to decide who may replace them; kept so they still can. */
export const CLIENT_START_HEADER = "x-overbridge-client-start";

/** The caller's build time (seconds since epoch), sent only when it has one: only a client of a newer build may replace the server. */
export const BUILD_HEADER = "x-overbridge-build";

/** The identity headers every client sends. */
export function clientHeaders(o: { version?: string; startedAtMs?: number; buildTime?: number } = {}) {
  const build = "buildTime" in o ? o.buildTime : overbridgeBuildTime();

  const identity = {
    [VERSION_HEADER]: o.version ?? overbridgeVersion(),
    [CLIENT_START_HEADER]: String(o.startedAtMs ?? PROCESS_START_MS),
  };

  return build === undefined ? identity : { ...identity, [BUILD_HEADER]: String(build) };
}

/** Set to anything non-empty to keep every caller on its own refresh and never start the server. */
export const serverDisabled = (): boolean => !!process.env.OVERBRIDGE_NO_SERVER;

const metaOf = () => join(root(), ".overbridge");
export const pidFile = (stem = SERVER_STEM) => join(metaOf(), `${stem}.pid`);

/** Names the server's files (`<stem>.sock`, `<stem>.pid`); the one clients connect to. */
export const SERVER_STEM = "server";

/** The files of the TS server when the Rust obd daemon fronts it: obd owns `server.sock` and `server.pid`. */
export const UPSTREAM_STEM = "server-ts";

/** Whether obd fronts the server: `rust.server` is `on` and the kill switch (`OVERBRIDGE_NO_RUST`) is not set. `off` and `shadow` keep the TS server on `server.sock`, the rollback (two daemons cannot share the socket). */
export const obdRequested = (mode: string, env: Record<string, string | undefined> = process.env): boolean => mode === "on" && !(env.OVERBRIDGE_NO_RUST && env.OVERBRIDGE_NO_RUST !== "0");

/** The obd binary: `$OVERBRIDGE_OBD_BIN`, else `obd` on the PATH; undefined when there is none. */
export const obdBinary = (): string | undefined => process.env.OVERBRIDGE_OBD_BIN || Bun.which("obd") || undefined;

/** The files a server started now serves under: behind obd when it is asked for and installed, else `server`. */
export const serveStem = (mode: string, env: Record<string, string | undefined> = process.env): string => (obdRequested(mode, env) && obdBinary() ? UPSTREAM_STEM : SERVER_STEM);

/** The pid the server's pid file holds, or undefined when it is missing or not a pid. */
export function readServerPid(stem = SERVER_STEM): number | undefined {
  try {
    const pid = Number(readFileSync(pidFile(stem), "utf8").trim());

    return Number.isInteger(pid) && pid > 0 ? pid : undefined;
  } catch {
    return undefined;
  }
}

/** Written by `overbridge server stop`, so the watchdog does not bring back a server the user stopped. */
export const stoppingFile = () => join(metaOf(), "server.stopping");

/** `<meta>/<stem>.sock`, or a short path under the runtime dir when that would not fit. */
export function socketPath(rootDir: string = root(), stem = SERVER_STEM): string {
  const direct = join(rootDir, ".overbridge", `${stem}.sock`);

  if (Buffer.byteLength(direct) < SOCKET_PATH_MAX) return direct;
  const hash = createHash("sha1").update(rootDir).digest("hex").slice(0, 12);

  // the uid keeps another user on a shared /tmp from binding the name first
  return join(process.env.XDG_RUNTIME_DIR || tmpdir(), `overbridge-${process.getuid?.() ?? 0}-${hash}${stem === SERVER_STEM ? "" : `-${stem}`}.sock`);
}

const PROCESS_START_MS = Date.now() - process.uptime() * 1000;

export interface Reply {
  status: number;
  body: string;
}

/** How long past its timeout a call may run: the socket timeout is idle time, this is the total. */
const HARD_DEADLINE_SLACK_MS = 200;

export type CallOptions = { timeoutMs: number; sock?: string; version?: string; startedAtMs?: number; buildTime?: number; /** A JSON request body. */ body?: string };

/**
 * One HTTP call over the server's socket. Resolves `undefined` when nothing answers (no socket, refused, timed out),
 * so the caller falls back to its local path.
 */
export function call(method: string, path: string, o: CallOptions): Promise<Reply | undefined> {
  if (serverDisabled()) return Promise.resolve(undefined);

  return new Promise((resolve) => {
    let settled = false;
    let req: ReturnType<typeof request> | undefined;

    // the socket timeout is an idle one: a server that trickles a reply would hold the hook past it, so the whole call has a deadline too
    const hard = setTimeout(() => done(undefined), o.timeoutMs + HARD_DEADLINE_SLACK_MS);

    const done = (r: Reply | undefined) => {
      if (settled) return;
      clearTimeout(hard);
      settled = true;
      // a reply still arriving after the deadline must not keep the socket (and a long-lived caller's memory) open
      req?.destroy();
      resolve(r);
    };

    try {
      const headers = Object.assign({ ...clientHeaders(o), connection: "close" }, o.body === undefined ? undefined : { "content-type": "application/json", "content-length": String(Buffer.byteLength(o.body)) });

      const sent = request(
        { socketPath: o.sock ?? socketPath(), method, path, agent: false, headers, timeout: o.timeoutMs },
        (res) => {
          const chunks: Buffer[] = [];
          res.on("data", (c: Buffer) => chunks.push(c));
          res.on("end", () => done({ status: res.statusCode ?? 0, body: Buffer.concat(chunks).toString() }));
          res.on("error", () => done(undefined));
        },
      );

      req = sent;
      sent.on("timeout", () => done(undefined));
      sent.on("error", () => done(undefined));
      sent.end(o.body);
    } catch {
      done(undefined);
    }
  });
}

/** Whether a start was attempted within `START_LOCK_MS`; if not, records one now. */
export function claimStart(now = Date.now()): boolean {
  const file = join(metaOf(), "server.start");

  try {
    if (now - statSync(file).mtimeMs < START_LOCK_MS) return false;
  } catch {
    // never started
  }

  try {
    mkdirSync(metaOf(), { recursive: true });
    closeSync(openSync(file, "a"));
    utimesSync(file, now / 1000, now / 1000);
  } catch {
    return false;
  }

  return true;
}

/** Start `overbridge serve` detached, at most once per `START_LOCK_MS` across every client. */
export function startServer(spawn: (cmd: string[]) => void = defaultSpawn, now = Date.now()): boolean {
  if (serverDisabled() || !claimStart(now)) return false;

  try {
    spawn([...selfCommand(), "serve"]);

    return true;
  } catch {
    return false;
  }
}

/** Start `overbridge serve` detached now, past the start throttle: `overbridge server restart` is the user asking. */
export function spawnServer(): void {
  defaultSpawn([...selfCommand(), "serve"]);
}

/** The passes obd runs in-process, so the server starts no `pass-tick` child for them (`PASS_ORDER` in `src/pass-schedule.ts`). */
const OBD_PASSES = ["usage", "reap", "reclaim", "priority"];

/** Start obd detached, fronting the TS server that `overbridge serve` runs under `UPSTREAM_STEM`. A second obd exits at once. */
export function spawnObd(bin: string, self: string[] = selfCommand(), spawn: (cmd: string[], env?: Record<string, string>) => void = defaultSpawn): void {
  const upstream = [...self, "serve"].flatMap((a) => ["--upstream-arg", a]);
  // obd runs the watch tick, so no sidebar starts one (`obdOwnsWatch`)
  const watch = self.flatMap((a) => ["--watch-arg", a]);
  const build = overbridgeBuildTime();
  // obd names itself `dev` without these, and every versioned client would then get a 409
  const version = { OVERBRIDGE_VERSION: overbridgeVersion() };
  const identity = build === undefined ? version : { ...version, OVERBRIDGE_BUILD_TIME: String(build) };
  const owned = OBD_PASSES.flatMap((p) => ["--own-pass", p]);
  spawn([bin, "--stem", SERVER_STEM, "--upstream-stem", UPSTREAM_STEM, ...owned, ...upstream, ...watch, "serve"], identity);
}

function defaultSpawn(cmd: string[], extraEnv: Record<string, string> = {}) {
  // blank the workspace a hook's Claude passes down, so the CPU priority pass never counts the server as that workspace's
  const env = { ...process.env, OVERBRIDGE_NAME: "", ...extraEnv };
  Bun.spawn({ cmd, cwd: process.env.HOME ?? "/", env, stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
}

/**
 * Ask the server to refresh `ws`'s top cache; it answers at once and refreshes behind the reply. False when no server
 * took the request (none answered, and one is being started; or it refused), so the hook refreshes on its own.
 */
export async function notifyRefresh(ws: string, o: { sock?: string; timeoutMs?: number; start?: boolean } = {}): Promise<boolean> {
  const callOpts: CallOptions = { timeoutMs: o.timeoutMs ?? 500 };

  if (o.sock) callOpts.sock = o.sock;
  const r = await call("POST", `/refresh/top/${encodeURIComponent(ws)}?async=1`, callOpts);

  if (!r && o.start !== false) startServer();

  return r?.status === 202;
}

const PID_WRITE_GRACE_MS = 2_000;

/** The inode at `path`, or undefined when nothing is there. */
export function inodeOf(path: string): number | undefined {
  try {
    return statSync(path).ino;
  } catch {
    return undefined;
  }
}

/** Whether a running server still holds what makes it reachable. */
export const ServerHold = { Held: "held", PidTaken: "pid-taken", SocketReplaced: "socket-replaced" } as const;

export type ServerHold = (typeof ServerHold)[keyof typeof ServerHold];

/**
 * What a server holds: the pid file naming it and the socket it bound. A start that raced it, or a stop that cleared
 * the files, leaves it running with no client able to reach it, so it has to notice and go.
 */
export function serverHold(o: { pidInFile: number | undefined; pid: number; socketInode: number | undefined; boundInode: number | undefined }): ServerHold {
  if (o.pidInFile !== o.pid) {
    return ServerHold.PidTaken;
  }

  return o.boundInode !== undefined && o.socketInode !== o.boundInode ? ServerHold.SocketReplaced : ServerHold.Held;
}

/** The pid a pid file holds: 0 for an empty file, one with no number, or one already gone. */
function readHolder(file: string): number {
  try {
    return Number(readFileSync(file, "utf8")) || 0;
  } catch {
    return 0;
  }
}

/** A hold check that reports a loss only on the second reading in a row: one failed read of the pid file proves nothing. */
export function holdTracker(read: () => ServerHold): () => ServerHold {
  let lostReadings = 0;

  return () => {
    const hold = read();
    lostReadings = hold === ServerHold.Held ? 0 : lostReadings + 1;

    return lostReadings >= 2 ? hold : ServerHold.Held;
  };
}

/** On exit, remove the socket and pid file only while they are still this server's, so a server that lost them leaves the new server's alone. */
export function releaseServerFiles(o: { sock: string; pidFile: string; boundInode: number | undefined; pid: number }) {
  if (o.boundInode !== undefined && inodeOf(o.sock) === o.boundInode) {
    rmSync(o.sock, { force: true });
  }

  if (readHolder(o.pidFile) === o.pid) {
    rmSync(o.pidFile, { force: true });
  }
}

/** Write `pid` into `file` if no live process holds it. Returns false when one does. */
export function takePidFile(file: string, alive: (pid: number) => boolean, pid = process.pid): boolean {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      writeFileSync(file, String(pid), { flag: "wx" });

      return true;
    } catch (e) {
      if (!(e instanceof Error && "code" in e && e.code === "EEXIST")) throw e;
      const holder = readHolder(file);

      // an empty file is a server that created it a moment ago and has not written its pid yet
      if (!holder && Date.now() - statSync(file).mtimeMs < PID_WRITE_GRACE_MS) return false;

      if (holder && holder !== pid && alive(holder)) return false;

      // stale: its process is gone. Another start may have replaced it since the read, so remove only the file still naming the dead holder
      if (readHolder(file) === holder) {
        rmSync(file, { force: true });
      }
    }
  }

  return false;
}
