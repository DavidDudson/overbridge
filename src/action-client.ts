import { readFileSync } from "node:fs";
import { join } from "node:path";
import { metaDir } from "./paths";
import { call as serverCall, type CallOptions, type Reply } from "./server-net";

/** The request schema the daemon accepts (`ob_action::SCHEMA_VERSION`). */
const SCHEMA_VERSION = 1;
const ROUTE = "/v1/action";
/** An action runs a real command, so it gets as long as the Rust client gives it. */
const ACTION_TIMEOUT_MS = 120_000;
/** The variables a request may carry (`ob_action::CARRIED_ENV`). */
const CARRIED_ENV = ["OVERBRIDGE_NAME", "OVERBRIDGE_TAB"] as const;
const HUMAN_TOKEN_FILE = "action-human-token";

/** The daemon actions a pane forwards to. */
export type PaneAction = "app-start" | "app-stop" | "button-press" | "watch-toggle" | "button-run" | "pr-ready" | "pr-draft" | "pr-merge" | "fit-heights";

/** What came back: `unreachable` leaves the command to the caller; `refused` and `indeterminate` are final and never retried locally. */
export type Sent =
  | { kind: "done"; ok: boolean; running: boolean; output: string; error: string }
  | { kind: "refused"; error: string }
  | { kind: "indeterminate"; why: string }
  | { kind: "unreachable" };

export interface SendOptions {
  /** Same key, same run: two frontends pressing the same thing share it. */
  key?: string;
  /** Read the human token and send it; only a person's frontend asks. */
  human?: boolean;
  client?: string;
  call?: (method: string, path: string, o: CallOptions) => Promise<Reply | undefined>;
  tokenFile?: string;
  cwd?: string;
}

let sequence = 0;

const humanToken = (file: string): string | undefined => {
  try {
    return readFileSync(file, "utf8").trim() || undefined;
  } catch {
    return undefined;
  }
};

/** `one line` of what an action said: its output when it worked, else its error. */
export const said = (sent: Sent & { kind: "done" }): string => (sent.ok ? sent.output : sent.error || sent.output).split("\n").find((line) => line.trim())?.trim() ?? (sent.ok ? "done" : "failed");

/** POST one action to the daemon. Unreachable when there is no daemon or it hosts no action route. */
export async function sendAction(action: PaneAction, args: Record<string, unknown>, o: SendOptions = {}): Promise<Sent> {
  const token = o.human ? humanToken(o.tokenFile ?? join(metaDir(), HUMAN_TOKEN_FILE)) : undefined;

  if (o.human && !token) return { kind: "unreachable" };
  const env = Object.fromEntries(CARRIED_ENV.flatMap((name) => (process.env[name] ? [[name, process.env[name]]] : [])));
  const pid = process.pid;
  const body = JSON.stringify({
    version: SCHEMA_VERSION,
    action,
    args,
    idempotencyKey: o.key ?? `pane-${pid}-${Date.now()}-${++sequence}`,
    clientId: o.client ?? `pane-${pid}`,
    ...(token ? { humanToken: token } : {}),
    cwd: o.cwd ?? process.cwd(),
    ...(Object.keys(env).length ? { env } : {}),
  });
  let written = false;
  const reply = await (o.call ?? serverCall)("POST", ROUTE, { timeoutMs: ACTION_TIMEOUT_MS, body, onSent: () => (written = true) });

  // nothing was written: no daemon took it. Once it was written the daemon may have run it, so the caller must not run it again
  if (!reply) return written ? { kind: "indeterminate", why: "the daemon did not answer" } : { kind: "unreachable" };

  if (reply.status === 404 || reply.status === 405) return { kind: "unreachable" };

  if (reply.status === 200) {
    try {
      const done = JSON.parse(reply.body) as { status: string; output?: string; error?: string };

      return { kind: "done", ok: done.status === "ok", running: done.status === "running", output: done.output ?? "", error: done.error ?? "" };
    } catch {
      return { kind: "indeterminate", why: "unreadable answer" };
    }
  }

  if (reply.status === 400 || reply.status === 403 || reply.status === 409) {
    try {
      return { kind: "refused", error: (JSON.parse(reply.body) as { error?: string }).error ?? reply.body };
    } catch {
      return { kind: "refused", error: reply.body };
    }
  }

  return { kind: "indeterminate", why: `the daemon answered ${reply.status}` };
}
