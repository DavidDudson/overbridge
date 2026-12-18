import { request, type IncomingMessage } from "node:http";
import { clientHeaders, serverDisabled, socketPath } from "./server-net";

// The agent session host in obd (`/session/*`, crates/obd/src/session_route.rs): the pane runs a thin client of it.

/** Set to run agents in obd's session host. Off by default: the agents are obd's children, so an obd restart (an upgrade) ends them. */
const SESSION_HOST_ENV = "OVERBRIDGE_SESSION_HOST";

const TAG_OUTPUT = 0;
const TAG_EXIT = 1;

/** Stands where the supervisor changes the argv, to find it again in an invocation built around it. */
const MARKER = "__overbridge_extra_marker__";
const POLL_MS = 250;
const CALL_TIMEOUT_MS = 5_000;

export interface Parsed {
  frames: Frame[];
  rest: Buffer;
}

interface Frame {
  tag: number;
  payload: Buffer;
}

/** The whole frames at the front of buf (tag u8, length u32 BE, payload) and what is left of a partial one. */
export function parseFrames(buf: Buffer): Parsed {
  const frames: Frame[] = [];
  let at = 0;

  while (buf.length - at >= 5) {
    const len = buf.readUInt32BE(at + 1);

    if (buf.length - at - 5 < len) break;
    frames.push({ tag: buf[at]!, payload: buf.subarray(at + 5, at + 5 + len) });
    at += 5 + len;
  }

  return { frames, rest: buf.subarray(at) };
}

interface Invocation {
  cmd: string[];
  cwd: string;
  env: Record<string, string>;
}

/** What comes before and after the part of an argv a restart changes, found by the marker; none when a wrapper hid it. */
export function splitAt(probe: readonly string[]): { head: string[]; tail: string[] } | undefined {
  const at = probe.indexOf(MARKER);

  return at < 0 ? undefined : { head: probe.slice(0, at), tail: probe.slice(at + 1) };
}

export const probeExtra = [MARKER];

interface Reply {
  status: number;
  body: string;
}

function send(method: string, path: string, body?: Buffer | string): Promise<Reply | undefined> {
  return new Promise((resolve) => {
    const payload = body === undefined ? undefined : Buffer.from(body);
    const headers = { ...clientHeaders(), connection: "close", "content-length": String(payload?.length ?? 0) };

    try {
      const req = request({ socketPath: socketPath(), method, path, agent: false, headers, timeout: CALL_TIMEOUT_MS }, (res) => {
        const chunks: Buffer[] = [];
        res.on("data", (c: Buffer) => chunks.push(c));
        res.on("end", () => resolve({ status: res.statusCode ?? 0, body: Buffer.concat(chunks).toString() }));
        res.on("error", () => resolve(undefined));
      });

      req.on("timeout", () => req.destroy());
      req.on("error", () => resolve(undefined));
      req.end(payload);
    } catch {
      resolve(undefined);
    }
  });
}

function openAttach(ws: string): Promise<IncomingMessage | undefined> {
  return new Promise((resolve) => {
    try {
      const req = request({ socketPath: socketPath(), method: "GET", path: `/session/${ws}/attach`, agent: false, headers: clientHeaders() }, (res) => resolve(res.statusCode === 200 ? res : undefined));
      req.on("error", () => resolve(undefined));
      req.end();
    } catch {
      resolve(undefined);
    }
  });
}

interface ExitPayload {
  code: number | null;
  signal: string | null;
}

function exitCodeOf(payload: Buffer): number {
  // SAFETY: obd writes the exit frame as {"code": number | null, "signal": string | null}.
  const exit = JSON.parse(payload.toString()) as ExitPayload;

  return exit.code ?? 1;
}

/** Write what the session printed to out until the stream ends; the exit code when it said how the agent ended. */
function pump(res: IncomingMessage, out: (b: Buffer) => void): Promise<number | undefined> {
  return new Promise((resolve) => {
    let rest: Buffer = Buffer.alloc(0);
    let code: number | undefined;
    res.on("data", (c: Buffer) => {
      const parsed = parseFrames(Buffer.concat([rest, c]));
      rest = parsed.rest;

      for (const f of parsed.frames) {
        if (f.tag === TAG_OUTPUT) out(f.payload);
        else if (f.tag === TAG_EXIT) code = exitCodeOf(f.payload);
      }
    });
    res.on("end", () => resolve(code));
    res.on("error", () => resolve(code));
    res.on("close", () => resolve(code));
  });
}

interface SessionList {
  sessions: Listed[];
}

interface Listed {
  id: string;
  pid: number | null;
  running: boolean;
  supervised: boolean;
}

async function listed(ws: string): Promise<{ down: true } | { row?: Listed }> {
  const r = await send("GET", "/session");

  if (!r || r.status !== 200) return { down: true };

  // SAFETY: obd answers GET /session with {"sessions": [{id, pid, running, supervised, exit}]}.
  return { row: (JSON.parse(r.body) as SessionList).sessions.find((s) => s.id === ws) };
}

const termSize = () => ({ rows: process.stdout.rows || 24, cols: process.stdout.columns || 80 });

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export interface Hosted {
  ws: string;
  meta: string;
  invoke: (extra: string[]) => Invocation;
  /** The first start's arguments, already resolved for resuming. */
  extra: string[];
}

async function spawnHosted(h: Hosted): Promise<boolean> {
  const split = splitAt(h.invoke(probeExtra).cmd);

  if (!split) return false;
  const inv = h.invoke(h.extra);
  const env = Object.fromEntries(Object.entries({ ...process.env, ...inv.env }).filter((e): e is [string, string] => e[1] !== undefined));
  const spawn = JSON.stringify({ id: h.ws, cwd: inv.cwd, env, ...termSize(), supervise: { ws: h.ws, meta: h.meta, head: split.head, extra: h.extra, tail: split.tail } });
  const started = await send("POST", "/session/spawn", spawn);

  return !!started && (started.status === 200 || (started.status === 409 && started.body.includes("already running")));
}

/** After the agent exits: wait until the supervisor runs it again (true) or the session is over (false). */
async function awaitRestart(ws: string): Promise<boolean> {
  for (;;) {
    await sleep(POLL_MS);
    const l = await listed(ws);

    if ("down" in l) return false;

    // the supervisor may have started it again already; attaching to a running session is always right
    if (l.row?.running) return true;

    if (!l.row?.supervised) {
      await send("POST", `/session/${ws}/reap`);

      return false;
    }
  }
}

/** Attach and pump output until the session ends for good; resolves the last exit code. */
async function attachLoop(ws: string): Promise<number> {
  let last = 1;

  for (;;) {
    const res = await openAttach(ws);

    if (!res) return last;
    const code = await pump(res, (b) => process.stdout.write(b));

    if (code === undefined) {
      // the stream dropped without an exit: reattach while the session still runs
      const l = await listed(ws);

      if ("down" in l || !l.row?.running) return last;
      continue;
    }

    last = code;

    // the supervisor starts it again after a delay, or the session stays down
    if (!(await awaitRestart(ws))) return last;
  }
}

/**
 * Run the workspace's agent in obd's session host and show it in this terminal until it ends for good. Resolves the agent's
 * exit code, or undefined when obd does not host sessions (none runs, an older build): the caller then supervises it itself.
 * The agent keeps running when this client goes; closing the pane (hang-up or terminate) sends the agent SIGTERM.
 */
export async function runHosted(h: Hosted): Promise<number | undefined> {
  if (serverDisabled() || !process.env[SESSION_HOST_ENV]) return undefined;

  if (!(await spawnHosted(h))) return undefined;

  const tty = process.stdin.isTTY;
  let queue: Promise<unknown> = Promise.resolve();
  const input = (b: Buffer) => (queue = queue.then(() => send("POST", `/session/${h.ws}/input`, b)));
  const resize = () => void send("POST", `/session/${h.ws}/resize`, JSON.stringify(termSize()));

  const stop = (signalNumber: number) => {
    void send("POST", `/session/${h.ws}/signal`, JSON.stringify({ signal: "term" })).then(() => process.exit(128 + signalNumber));
  };

  const onTerm = () => stop(15);
  const onHup = () => stop(1);

  if (tty) process.stdin.setRawMode(true);
  process.stdin.on("data", input);
  process.stdin.resume();
  process.stdout.on("resize", resize);
  process.on("SIGTERM", onTerm);
  process.on("SIGHUP", onHup);

  try {
    return await attachLoop(h.ws);
  } finally {
    process.stdin.off("data", input);
    process.stdout.off("resize", resize);
    process.off("SIGTERM", onTerm);
    process.off("SIGHUP", onHup);

    if (tty) process.stdin.setRawMode(false);
    process.stdin.pause();
  }
}
