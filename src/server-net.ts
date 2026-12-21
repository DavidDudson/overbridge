import { createHash } from "node:crypto";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { root } from "./paths";
import { overbridgeBuildTime, overbridgeVersion } from "./version";

/**
 * The client half of the server, on node builtins only: the agent hook imports it, and the hook runs on every tool
 * call. */

/** sockaddr_un holds 104 bytes on macOS (108 on Linux); stay under the smaller. */
const SOCKET_PATH_MAX = 104;

const VERSION_HEADER = "x-overbridge-version";

/** When the calling process started (ms since epoch). Servers of older builds used it to decide who may replace them; kept so they still can. */
const CLIENT_START_HEADER = "x-overbridge-client-start";

/** The caller's build time (seconds since epoch), sent only when it has one: only a client of a newer build may replace the server. */
const BUILD_HEADER = "x-overbridge-build";

/** The identity headers every client sends. */
function clientHeaders(o: { version?: string; startedAtMs?: number; buildTime?: number } = {}) {
  const build = "buildTime" in o ? o.buildTime : overbridgeBuildTime();

  const identity = {
    [VERSION_HEADER]: o.version ?? overbridgeVersion(),
    [CLIENT_START_HEADER]: String(o.startedAtMs ?? PROCESS_START_MS),
  };

  return build === undefined ? identity : { ...identity, [BUILD_HEADER]: String(build) };
}

/** Set to anything non-empty to keep every caller on its own refresh and never start the server. */
export const serverDisabled = (): boolean => !!process.env.OVERBRIDGE_NO_SERVER;

/** Names the server's files (`<stem>.sock`, `<stem>.pid`); the one clients connect to. */
const SERVER_STEM = "server";

/** `<meta>/<stem>.sock`, or a short path under the runtime dir when that would not fit. */
function socketPath(rootDir: string = root(), stem = SERVER_STEM): string {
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

export type CallOptions = { timeoutMs: number; sock?: string; version?: string; startedAtMs?: number; buildTime?: number; /** A JSON request body. */ body?: string; /** Called once the whole request is written: a failure after it may have reached the server. */ onSent?: () => void };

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
      sent.on("finish", () => o.onSent?.());
      sent.on("timeout", () => done(undefined));
      sent.on("error", () => done(undefined));
      sent.end(o.body);
    } catch {
      done(undefined);
    }
  });
}
