import { createHash } from "node:crypto";
import { closeSync, mkdirSync, openSync, readFileSync, statSync, utimesSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isJsonObject, parseJson, stringField } from "./json";
import { root, selfCommand } from "./paths";
import { overbridgeBuildTime, overbridgeVersion } from "./version";

/**
 * The client half of the server, on node builtins only: the agent hook imports it, and the hook runs on every tool
 * call. `server-client.ts` builds the richer calls (refresh and wait for the cache) on top.
 */

/** sockaddr_un holds 104 bytes on macOS (108 on Linux); stay under the smaller. */
const SOCKET_PATH_MAX = 104;

/** A client starts the server at most this often. */
const START_LOCK_MS = 30_000;
const VERSION_HEADER = "x-overbridge-version";

/** When the calling process started (ms since epoch). Servers of older builds used it to decide who may replace them; kept so they still can. */
const CLIENT_START_HEADER = "x-overbridge-client-start";

/** The caller's build time (seconds since epoch), sent only when it has one: only a client of a newer build may replace the server. */
const BUILD_HEADER = "x-overbridge-build";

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
const pidFile = (stem = SERVER_STEM) => join(metaOf(), `${stem}.pid`);

/** Names the server's files (`<stem>.sock`, `<stem>.pid`); the one clients connect to. */
const SERVER_STEM = "server";

/** The obd binary: `$OVERBRIDGE_OBD_BIN`, else `obd` on the PATH; undefined when there is none. */
const obdBinary = (): string | undefined => process.env.OVERBRIDGE_OBD_BIN || Bun.which("obd") || undefined;

/** The pid the server's pid file holds, or undefined when it is missing or not a pid. */
export function readServerPid(stem = SERVER_STEM): number | undefined {
  try {
    const pid = Number(readFileSync(pidFile(stem), "utf8").trim());

    return Number.isInteger(pid) && pid > 0 ? pid : undefined;
  } catch {
    return undefined;
  }
}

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
function claimStart(now = Date.now()): boolean {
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

/** Start obd detached, at most once per `START_LOCK_MS` across every client. False with no obd installed. */
export function startServer(spawn: (cmd: string[], env?: Record<string, string>) => void = defaultSpawn, now = Date.now()): boolean {
  const bin = obdBinary();

  if (serverDisabled() || !bin || !claimStart(now)) return false;

  try {
    spawnObd(bin, selfCommand(), spawn);

    return true;
  } catch {
    return false;
  }
}

/** The passes obd runs in-process, (`PASS_ORDER` in `crates/obd/src/pass.rs`). */
const OBD_PASSES = ["usage", "reap", "reclaim", "priority"];

/** The command and environment that run obd in the foreground: obd is the server, and a second one exits at once. */
interface ObdCommand {
  cmd: string[];
  env: Record<string, string>;
}

function obdCommand(bin: string, self: string[] = selfCommand()): ObdCommand {
  // obd runs the watch tick itself; no sidebar does
  const watch = self.flatMap((a) => ["--watch-arg", a]);
  const build = overbridgeBuildTime();
  // obd names itself `dev` without these, and every versioned client would then get a 409
  const version = { OVERBRIDGE_VERSION: overbridgeVersion() };
  const identity = build === undefined ? version : { ...version, OVERBRIDGE_BUILD_TIME: String(build) };
  const owned = OBD_PASSES.flatMap((p) => ["--own-pass", p]);

  return { cmd: [bin, "--stem", SERVER_STEM, ...owned, ...watch, "serve"], env: identity };
}

/** Start obd detached. */
function spawnObd(bin: string, self: string[] = selfCommand(), spawn: (cmd: string[], env?: Record<string, string>) => void = defaultSpawn): void {
  const { cmd, env } = obdCommand(bin, self);

  spawn(cmd, env);
}

function defaultSpawn(cmd: string[], extraEnv: Record<string, string> = {}) {
  // blank the workspace a hook's Claude passes down, so the CPU priority pass never counts the server as that workspace's
  const env = { ...process.env, OVERBRIDGE_NAME: "", ...extraEnv };
  Bun.spawn({ cmd, cwd: process.env.HOME ?? "/", env, stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
}

/** The envelope version; the daemon refuses another (`SCHEMA_VERSION` of the `ob-tui-action` crate). */
const ACTION_SCHEMA = 1;

/** An action may run a command for minutes; the daemon cuts it at `actions.run-timeout`, so the pane waits a little past the default. */
const ACTION_TIMEOUT_MS = 11 * 60_000;

export interface ActionResult {
  /** `done` when the command exited 0. */
  status: "done" | "failed";
  /** The end of the command's output. */
  output: string;
  error?: string;
}

/**
 * Ask the daemon to carry out `action`. Resolves `undefined` when the daemon cannot take it (none running, `actions.enabled` off, another
 * schema), so the caller runs the work itself; a result of `failed` means the daemon ran it and it failed, which the caller must not repeat locally.
 * Callers pass the same `key` for the same decision, so two frontends that both act on what they show cause one effect.
 */
export async function serverAction(action: string, args: Record<string, unknown>, key: string, o: { sock?: string; start?: boolean; clientId?: string } = {}): Promise<ActionResult | undefined> {
  const body = JSON.stringify({ schema: ACTION_SCHEMA, action, args, idempotencyKey: key, clientId: o.clientId ?? "tui" });
  const r = await call("POST", "/v1/action", { timeoutMs: ACTION_TIMEOUT_MS, sock: o.sock, body });

  if (!r && o.start !== false) startServer();

  if (r?.status !== 200) return undefined;

  try {
    const reply = parseJson(r.body);

    if (!isJsonObject(reply)) return undefined;

    const status = stringField(reply, "status");

    if (status !== "done" && status !== "failed") return undefined;

    const error = stringField(reply, "error");

    return { status, output: stringField(reply, "output") ?? "", ...(error ? { error } : {}) };
  } catch {
    return undefined;
  }
}

/** How long two presses of one repeatable action count as one: two frontends that act on what they both show land in the same window. */
const PRESS_WINDOW_MS = 10_000;

/**
 * The idempotency key of a repeatable action (icebox, thaw, an app stop, a removal): its parts and the 10 s window it was pressed in, so the
 * same press from two frontends is one action and a press a minute later, after the state changed back, is a new one.
 */
export const pressKey = (parts: readonly string[], nowMs: number = Date.now()): string => `${parts.join(":")}:${Math.floor(nowMs / PRESS_WINDOW_MS)}`;
