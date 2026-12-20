/**
 * The TUI's side of the daemon's action API: one mutation is a `POST /v1/action` that obd runs, so the sidebar and the GUI
 * share one owner for it. A daemon that is down or hosts no route is `unreachable` and the caller runs the command itself;
 * a refusal or an answer that never came is final and is never run again here (`.agents/rules/action-api.md`).
 */
import { type Finished, spawnAsync } from "./child";
import { selfCommand } from "./paths";
import { type Reply, call } from "./server-net";

/** The wire version the daemon accepts; it refuses another with a 409. */
const SCHEMA_VERSION = 1;

const ROUTE = "/v1/action";

/** Set by obd on the command it starts for an action, so that command never asks the daemon again. */
const LOCAL_VAR = "OVERBRIDGE_ACTION_LOCAL";

/** The caller identity variables the daemon accepts; it refuses any other. */
const CARRIED_ENV = ["OVERBRIDGE_NAME", "OVERBRIDGE_TAB"] as const;

const ACTION_TIMEOUT_MS = 120_000;

/** A call that failed after this long waited on a daemon that took the request, not on a missing socket. */
const CONNECT_BOUND_MS = 5_000;

type ActionName = "start" | "icebox" | "thaw" | "send" | "layout-pane";

/** The arguments of one action: plain words, text and flags. */
type ActionArgs = Record<string, string | boolean>;

type Status = "ok" | "failed" | "running";

export type Sent =
  | { kind: "done"; status: Status; output: string; error: string }
  | { kind: "refused"; error: string }
  | { kind: "unreachable" }
  | { kind: "indeterminate"; why: string };

/** The ports of one send: the socket call, the clock, the key and the caller's scene, faked in tests. */
export interface ActionDeps {
  call: (method: string, path: string, o: { timeoutMs: number; body: string }) => Promise<Reply | undefined>;
  nowMs: () => number;
  key: () => string;
  cwd: () => string;
  /** The caller identity variables, by name. */
  env: (name: string) => string | undefined;
}

let keySequence = 0;

const defaults: ActionDeps = {
  call,
  nowMs: () => Date.now(),
  key: () => `tui-${process.pid}-${Date.now()}-${keySequence++}`,
  cwd: () => process.cwd(),
  env: (name) => process.env[name],
};

/** What the daemon's JSON answer may hold; every field is checked before it is read. */
interface Answer {
  status?: string;
  output?: string;
  error?: string;
}

function parsed(body: string): Answer {
  try {
    const answer: Answer | null = JSON.parse(body);

    return answer ?? {};
  } catch {
    return {};
  }
}

const isStatus = (text: string | undefined): text is Status => text === "ok" || text === "failed" || text === "running";

function answered(reply: Reply): Sent {
  const answer = parsed(reply.body);

  switch (reply.status) {
    case 200:
      return isStatus(answer.status)
        ? { kind: "done", status: answer.status, output: answer.output ?? "", error: answer.error ?? "" }
        : { kind: "indeterminate", why: "unreadable answer" };
    case 400:
    case 403:
    case 409:
      return { kind: "refused", error: answer.error ?? reply.body };
    case 404:
    case 405:
      return { kind: "unreachable" };
    default:
      return { kind: "indeterminate", why: `the daemon answered ${reply.status}` };
  }
}

/** Ask the daemon to run `action` with `args`; the key makes a repeat answer with the first run. */
export async function sendAction(action: ActionName, args: ActionArgs, deps: ActionDeps): Promise<Sent> {
  // the command obd started for an action must run here, or it would ask itself
  if (deps.env(LOCAL_VAR)) return { kind: "unreachable" };

  const env = Object.fromEntries(CARRIED_ENV.flatMap((name) => (deps.env(name) ? [[name, deps.env(name)]] : [])));
  const body = JSON.stringify({ version: SCHEMA_VERSION, action, args, idempotencyKey: deps.key(), clientId: "tui", cwd: deps.cwd(), env });
  const began = deps.nowMs();
  const reply = await deps.call("POST", ROUTE, { timeoutMs: ACTION_TIMEOUT_MS, body });

  if (reply) return answered(reply);

  return deps.nowMs() - began >= CONNECT_BOUND_MS ? { kind: "indeterminate", why: "the daemon did not answer in time" } : { kind: "unreachable" };
}

function ended(result: Sent): Finished | undefined {
  switch (result.kind) {
    case "unreachable":
      return undefined;
    case "refused":
      return { code: 1, stderr: `overbridge: ${result.error}\n` };
    case "indeterminate":
      return { code: 1, stderr: `overbridge: ${result.why}; the command may have run, check before repeating it\n` };
    case "done":
      return { code: result.status === "ok" ? 0 : 1, stderr: result.status === "running" ? `overbridge: the action is still running\n${result.error}` : result.error };
  }
}

/** Run `action` through the daemon and report it as a finished command; undefined when no daemon took it, so the caller runs it. */
export async function forwarded(action: ActionName, args: ActionArgs, deps: ActionDeps = defaults): Promise<Finished | undefined> {
  return ended(await sendAction(action, args, deps));
}

/** Run `action` through the daemon, or `local` when no daemon took it; a refusal or an unanswered request is final and `local` never runs. */
export async function runAction(action: ActionName, args: ActionArgs, local: () => Promise<Finished>, deps?: ActionDeps): Promise<Finished> {
  return (await forwarded(action, args, deps)) ?? local();
}

/** The pane button of a tab as the daemon's `layout-pane` action; `open` never closes a pane that is open, `anchor` is the pane an overlay opens over. Without a daemon it runs `layout pane` here. */
export function pressLayoutPane(ws: string, pane: string, extra: { open?: boolean; anchor?: string } = {}, deps?: ActionDeps, run: (cmd: string[]) => Promise<Finished> = spawnAsync): Promise<Finished> {
  const flags: [string, string | boolean][] = [];
  const words: string[] = [];

  if (extra.open) {
    flags.push(["open", true]);
    words.push("--open");
  }

  if (extra.anchor) {
    flags.push(["anchor", extra.anchor]);
    words.push("--anchor", extra.anchor);
  }

  const args: ActionArgs = Object.fromEntries([["workspace", ws], ["pane", pane], ...flags]);

  return runAction("layout-pane", args, () => run([...selfCommand(), "layout", "pane", ws, pane, ...words]), deps);
}
