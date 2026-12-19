// `overbridge request`: an agent asks for one command it may not run itself, the user decides, and the result comes back.
//
// Agent side: `request [--why text] -- argv...`, `request status|wait <id>`. User side (refused under an agent): `ls|show|approve|deny|revoke|grants`.
// Everything returns the text to print and an exit code, over injectable deps, so the whole flow is testable.
import { parseArgs } from "node:util";
import { resolve } from "node:path";
import { homedir } from "node:os";
import { currentWorkspace, metaDir, realPath, root, workspaceOf } from "./paths";
import { type RequestConfig } from "./project-config";
import { loadRootLayers } from "./config-read";
import { classify, refuse, WHY_MAX, within } from "./request-policy";
import { readOrigin } from "./request-origin";
import { approve, deny, policyCtx, resolveProgram, runNow, type RunDeps, safePath } from "./request-run";
import { argvKeyOf, audit, createRequest, Decision, effectiveStatus, findGrant, HOUR_MS, isTerminal, type Limits, listGrants, listRequests, readRequest, type RequestRecord, revokeGrants, Status } from "./request-store";
import { ageText, describeRequest, shortId } from "./request-view";
import { agentModsRefusal, ancestorNames } from "./mods";
import { readState } from "./state";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge request --why <text> [--cwd <dir>] [--timeout <s>] [--wait <s> | --no-wait] -- <program> [args...]
       overbridge request status|wait <id> [--wait <s>]`;

const USER_USAGE = `user commands: overbridge request ls [--all] | show <id> | approve <id> [--workspace] | deny <id> | grants | revoke <workspace>`;

/** Exit codes an agent can branch on, besides the command's own. */
export const EXIT_PENDING = 75;
export const EXIT_EXPIRED = 76;
export const EXIT_REFUSED = 77;

export interface CmdDeps {
  meta: string;
  root: string;
  home: string;
  env: Readonly<Record<string, string | undefined>>;
  /** The folder the command was run from. */
  cwd: string;
  /** The workspace this process is bound to, if any. */
  ws?: string;
  real: (p: string) => string;
  now: () => number;
  sleep: (ms: number) => Promise<void>;
  config: RequestConfig;
  /** Whether an agent runs this process (CLAUDECODE, or a claude ancestor). User commands refuse then. */
  underAgent: boolean;
  /** The bound workspace is an admin workspace: like an agent, it never decides requests. */
  admin?: boolean;
  /** A person at a terminal. */
  interactive: boolean;
  confirm: (question: string) => boolean;
  exec?: RunDeps["exec"];
}

export interface Reply {
  code: number;
  text: string;
}

const reply = (code: number, ...lines: string[]): Reply => ({ code, text: lines.join("\n") });

export const limitsOf = (c: RequestConfig): Limits => ({ maxPending: c.maxPending, expiryMs: c.expirySeconds * 1000, maxPerHour: c.maxPerHour, grantMs: c.grantHours * HOUR_MS });

export const runDeps = (d: CmdDeps): RunDeps => ({ root: d.root, meta: d.meta, home: d.home, env: d.env, real: d.real, now: d.now, passEnv: d.config.env, outputBytes: d.config.outputBytes, limits: limitsOf(d.config), exec: d.exec });

export interface Submit {
  argv: string[];
  why: string;
  cwd?: string;
  timeoutSeconds?: number;
  waitSeconds?: number;
}

const DEFAULT_WAIT_SECONDS = 100;

/** Each run of control characters (C0 and DEL) becomes one space. */
function controlsToSpace(text: string): string {
  let out = "";
  let inRun = false;

  for (const ch of text) {
    const code = ch.charCodeAt(0);
    const control = code < 0x20 || code === 0x7f;

    if (!control || !inRun) out += control ? " " : ch;
    inRun = control;
  }

  return out;
}

const FLAGS = ["--why", "--cwd", "--timeout", "--wait", "--no-wait"];

/**
 * `-- argv...` ends the flags. Without `--`, the argv is everything before the first flag, so a request can still read
 * `overbridge request git status --why x`; an argument named like a flag needs the `--` form.
 */
export function parseSubmit(args: readonly string[]): Submit {
  const dashes = args.indexOf("--");
  const firstFlag = args.findIndex((a) => FLAGS.some((f) => a === f || a.startsWith(`${f}=`)));
  const flagsAt = dashes >= 0 ? 0 : firstFlag < 0 ? args.length : firstFlag;
  const flagEnd = dashes >= 0 ? dashes : args.length;
  const argv = dashes >= 0 ? args.slice(dashes + 1) : args.slice(0, flagsAt);

  const { values, positionals } = parseArgs({
    args: args.slice(flagsAt, flagEnd),
    options: { why: { type: "string" }, cwd: { type: "string" }, timeout: { type: "string" }, wait: { type: "string" }, "no-wait": { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });

  if (positionals.length) throw new OverbridgeError(`unexpected ${positionals[0]} before --: put the command after --\n${USAGE}`);
  const why = controlsToSpace(values.why ?? "").trim();

  if (!why) throw new OverbridgeError(`--why is required: say what the command is for and why the agent cannot do it itself\n${USAGE}`);

  if (why.length > WHY_MAX) throw new OverbridgeError(`--why is longer than ${WHY_MAX} characters`);

  if (argv.length === 0) throw new OverbridgeError(`no command given\n${USAGE}`);

  const whole = (name: string, text: string | undefined, min: number): number | undefined => {
    if (text === undefined) return undefined;
    const n = Number(text);

    if (!Number.isInteger(n) || n < min) throw new OverbridgeError(`--${name} expects a whole number of seconds, ${min} or more (got '${text}')`);

    return n;
  };

  const parsed: Submit = { argv, why, timeoutSeconds: whole("timeout", values.timeout, 1), waitSeconds: values["no-wait"] ? 0 : whole("wait", values.wait, 0) };

  if (values.cwd !== undefined) parsed.cwd = values.cwd;

  return parsed;
}

/** The bracketed tail of a finished request: its exit, time and why its output may be cut. */
const finishNote = (r: RequestRecord["result"]): string => {
  const cut = r?.timedOut ? "timed out and was killed" : r?.truncated ? "output cut at the limit" : "";

  return `exit ${r?.exit ?? "none"}${r ? `, ${Math.round(r.ms)} ms` : ""}${cut ? `, ${cut}` : ""}`;
};

const finishedReply = (rec: RequestRecord, status: Status, id: string): Reply => {
  const r = rec.result;

  return reply(r?.timedOut ? 124 : (r?.exit ?? 1), ...(r?.output ? [r.output.replace(/\n$/, "")] : []), `[request ${id}: ${status}, ${finishNote(r)}]`);
};

/** What an agent sees for a request in `rec`'s state: its output and the command's own exit code when it ran. */
function outcomeReply(rec: RequestRecord, now: number): Reply {
  const status = effectiveStatus(rec, now);
  const id = shortId(rec.id);

  switch (status) {
    case Status.Done:
    case Status.Failed:
      return finishedReply(rec, status, id);

    case Status.Denied:
      return reply(EXIT_REFUSED, `[request ${id}: the user denied it; do not ask again, and do not look for another way to run it]`);

    case Status.Expired:
      return reply(EXIT_EXPIRED, `[request ${id}: expired with no decision; ask the user in chat if it is still needed]`);

    case Status.Refused:
      return reply(EXIT_REFUSED, `[request ${id}: refused: ${rec.refusal ?? "policy"}]`);

    case Status.Manual:
      return reply(EXIT_REFUSED, `[request ${id}: a sudo command never runs from a request. The user can run it themselves from a terminal: ${rec.argv.map((a) => JSON.stringify(a)).join(" ")}]`);

    default:
      return reply(EXIT_PENDING, `[request ${id}: ${status}; check again with: overbridge request wait ${rec.id}]`);
  }
}

const waitFor = async (d: CmdDeps, id: string, seconds: number): Promise<RequestRecord | undefined> => {
  const until = d.now() + seconds * 1000;

  for (;;) {
    const rec = readRequest(d.meta, id);

    if (!rec || isTerminal(effectiveStatus(rec, d.now())) || d.now() >= until) return rec;
    await d.sleep(500);
  }
};

interface Where {
  ws: string;
  cwd: string;
}

/** The workspace and folder a request is for, or the refusal when there is none or the folder is outside it. */
function locate(s: Submit, d: CmdDeps): Where | Reply {
  const ws = d.ws;

  if (!ws) return reply(EXIT_REFUSED, "overbridge request: run this from a workspace");
  const wsDir = d.real(resolve(d.root, ws));
  const cwd = d.real(resolve(d.cwd, s.cwd ?? "."));

  return within(cwd, wsDir) ? { ws, cwd } : reply(EXIT_REFUSED, `overbridge request: ${cwd} is not inside workspace ${ws}`);
}

/** A pre-approved argv runs here, in the agent's process, only on a turn with no outside text, and only after the same checks. */
async function runIfApproved(rec: RequestRecord, where: Where, d: CmdDeps): Promise<Reply | undefined> {
  const allowed = d.config.allow.some((a) => argvKeyOf(a) === rec.argvKey);

  if (rec.tainted || !(allowed || findGrant(d.meta, where.ws, rec.argvKey, where.cwd, d.now()))) return undefined;
  const ran = await runNow(rec, allowed ? Decision.Allowed : Decision.Workspace, runDeps(d));

  return ran.ok ? outcomeReply(ran.record, d.now()) : reply(EXIT_REFUSED, `overbridge request: ${ran.reason}`);
}

/** An agent asks: judge the argv, store it, run it at once only if the user already allowed exactly it, else wait for the user. */
export async function submit(s: Submit, d: CmdDeps): Promise<Reply> {
  const where = locate(s, d);

  if (!("ws" in where)) return where;
  const { ws, cwd } = where;
  const timeoutMs = Math.min(s.timeoutSeconds ?? d.config.timeoutSeconds, d.config.timeoutSeconds) * 1000;
  const program = resolveProgram(s.argv[0] ?? "", safePath(d.env.PATH, d.root), d.real);
  const verdict = program ? classify(s.argv, policyCtx({ ws, cwd }, runDeps(d), program)) : refuse(`${s.argv[0]} is not an executable on a safe PATH`);

  if (verdict.kind === "deny") {
    audit(d.meta, "rejected", { id: "-", ws, argvKey: argvKeyOf(s.argv), argv: s.argv.slice(0, 1) }, d.now(), { reason: verdict.reason });

    return reply(EXIT_REFUSED, `overbridge request: refused, this can never be requested: ${verdict.reason}`);
  }

  const origin = readOrigin(d.meta, ws);
  const taint = origin ? origin.taint : ["no hook record of this turn, so it is treated as tainted"];

  const made = createRequest(d.meta, { argv: s.argv, cwd, ws, session: origin?.session, turn: origin?.turn, why: s.why, tainted: taint.length > 0, taint, timeoutMs, manual: verdict.kind === "manual" }, limitsOf(d.config), d.now());

  if (!made.ok) return reply(EXIT_REFUSED, `overbridge request: ${made.reason}`);

  if (verdict.kind === "manual") return outcomeReply(made.record, d.now());
  const ran = await runIfApproved(made.record, where, d);

  if (ran) return ran;
  const waited = await waitFor(d, made.record.id, s.waitSeconds ?? DEFAULT_WAIT_SECONDS);

  return outcomeReply(waited ?? made.record, d.now());
}

/** `status` and `wait`: an agent reads its own workspace's request by id; anyone else's looks missing. */
export async function followUp(sub: "status" | "wait", id: string, waitSeconds: number, d: CmdDeps): Promise<Reply> {
  const rec = readRequest(d.meta, id);

  if (!rec || rec.ws !== d.ws) return reply(EXIT_REFUSED, "overbridge request: no such request");

  return outcomeReply(sub === "wait" ? ((await waitFor(d, id, waitSeconds)) ?? rec) : rec, d.now());
}

/** The record named by `idOrPrefix`: a full id, or a prefix of at least 6 characters that only one request has. */
function findByPrefix(d: Pick<CmdDeps, "meta">, idOrPrefix: string): RequestRecord | { problem: string } {
  if (idOrPrefix.length < 6) return { problem: "give at least 6 characters of the id" };
  const hits = listRequests(d.meta).filter((r) => r.id.startsWith(idOrPrefix));

  if (hits.length === 1) return hits[0]!;

  return { problem: hits.length === 0 ? `no request starts with ${idOrPrefix}` : `${hits.length} requests start with ${idOrPrefix}: give more of the id` };
}

const row = (r: RequestRecord, now: number): string => `${shortId(r.id)}  ${effectiveStatus(r, now).padEnd(8)}  ${r.ws.padEnd(24)}  ${ageText(now - r.createdAt).padStart(4)}  ${r.tainted ? "TAINTED " : "        "}${r.argv.slice(0, 4).join(" ").slice(0, 60)}`;

const listCommand = (args: readonly string[], d: CmdDeps, now: number): Reply => {
  const all = args.includes("--all");
  const rows = listRequests(d.meta).filter((r) => all || [Status.Pending, Status.Manual].includes(effectiveStatus(r, now)));

  return reply(0, ...(rows.length ? rows.map((r) => row(r, now)) : ["no requests"]));
};

const grantsCommand = (d: CmdDeps, now: number): Reply => {
  const grants = listGrants(d.meta, now);

  return reply(0, ...(grants.length ? grants.map((g) => `${g.ws}  ${g.cwd}  ${g.argvKey.slice(0, 8)}  ends in ${ageText(g.expiresAt - now)}`) : ["no workspace grants"]));
};

/** The question the user confirms before `sub` acts on a request. */
const confirmQuestion = (sub: string, scope: Decision): string => (sub === "approve" ? `Run this exactly as shown${scope === Decision.Workspace ? ", and again for this workspace while no outside text is in play" : ""}? [y/N] ` : "Deny this request? [y/N] ");

/** `show`, `approve` and `deny`: the request named by a prefix of its id; approval needs a person at a terminal who confirms after reading the whole request. */
async function decideCommand(sub: string, args: readonly string[], d: CmdDeps, now: number): Promise<Reply> {
  const [id, ...flags] = args;

  if (!id || !["show", "approve", "deny"].includes(sub) || flags.some((f) => f !== "--workspace")) return reply(1, USER_USAGE);
  const found = findByPrefix(d, id);

  if (!("id" in found)) return reply(1, `overbridge request: ${found.problem}`);
  const text = describeRequest(found, now);

  if (sub === "show") return reply(0, ...text);

  if (!d.interactive) return reply(1, "overbridge request: approving and denying need a terminal: run it in a terminal");
  const scope = flags.includes("--workspace") ? Decision.Workspace : Decision.Once;

  if (!d.confirm([...text, "", confirmQuestion(sub, scope)].join("\n"))) return reply(1, "not confirmed: nothing changed");

  if (sub === "deny") {
    const out = deny(found.id, found.digest, d);

    return out.ok ? reply(0, `denied ${shortId(found.id)}`) : reply(1, `overbridge request: ${out.reason}`);
  }

  const out = await approve(found.id, scope, found.digest, runDeps(d));

  return out.ok ? outcomeReply(out.record, d.now()) : reply(1, `overbridge request: ${out.reason}`);
}

/** The user's side. Refused under an agent, and approval needs a person at a terminal who confirms after reading the whole request. */
export async function userCommand(sub: string, args: readonly string[], d: CmdDeps): Promise<Reply> {
  if (d.underAgent || d.admin) return reply(EXIT_REFUSED, "overbridge request: approving, denying and listing requests are the user's: run this from a terminal outside Claude, in no admin workspace");
  const now = d.now();

  if (sub === "ls") return listCommand(args, d, now);

  if (sub === "grants") return grantsCommand(d, now);

  if (sub !== "revoke") return decideCommand(sub, args, d, now);
  const [ws] = args;

  return ws ? reply(0, `revoked ${revokeGrants(d.meta, ws, undefined, now)} grant(s) of ${ws}`) : reply(1, USER_USAGE);
}

/** Whether `ws` is an admin workspace; a state file that cannot be read counts as one, so a doubt refuses. */
export function isAdminWorkspace(ws: string | undefined): boolean {
  if (ws === undefined) return false;

  try {
    return readState().workspaces[ws]?.admin !== undefined;
  } catch {
    return true;
  }
}

/** The workspace this process is in: OVERBRIDGE_NAME must agree with the folder, so a name set by hand cannot speak for another workspace. */
export function boundWorkspace(cwd: string): string | undefined {
  const named = currentWorkspace(cwd);
  const byFolder = workspaceOf(cwd);

  return named !== undefined && byFolder !== undefined && named !== byFolder ? undefined : named;
}

export function defaultDeps(): CmdDeps {
  const real = realPath;

  return {
    meta: metaDir(),
    root: root(),
    home: homedir(),
    env: process.env,
    cwd: real(process.cwd()),
    ws: boundWorkspace(real(process.cwd())),
    real,
    now: Date.now,
    sleep: (ms) => Bun.sleep(ms),
    config: loadRootLayers().request,
    underAgent: agentModsRefusal(process.env, ancestorNames()) !== undefined || ancestorNames().includes("agy"),
    admin: isAdminWorkspace(boundWorkspace(real(process.cwd()))),
    interactive: process.stdin.isTTY === true,
    confirm: (q) => (prompt(q) ?? "").trim().toLowerCase() === "y",
  };
}

const USER_SUBS = ["ls", "show", "approve", "deny", "revoke", "grants"];

/** `status` and `wait` from the command line: one id and an optional `--wait`. */
async function followUpCommand(sub: "status" | "wait", rest: readonly string[], d: CmdDeps): Promise<Reply> {
  const { values, positionals } = parseArgs({ args: rest, options: { wait: { type: "string" } }, allowPositionals: true, strict: true });
  const seconds = values.wait === undefined ? DEFAULT_WAIT_SECONDS : Number(values.wait);

  if (positionals.length !== 1 || !Number.isInteger(seconds) || seconds < 0) throw new OverbridgeError(USAGE);

  return followUp(sub, positionals[0]!, seconds, d);
}

/** The reply to `overbridge request ${args}`. */
async function route(args: readonly string[], d: CmdDeps): Promise<Reply> {
  const [first, ...rest] = args;
  const help = first === undefined || first === "help" || first === "--help";

  if (!d.config.enabled && !help) return reply(EXIT_REFUSED, "overbridge request: requests are turned off (request.enabled is false in the root config.yml)");

  if (first === "status" || first === "wait") return followUpCommand(first, rest, d);

  if (first !== undefined && USER_SUBS.includes(first)) return userCommand(first, rest, d);

  if (help) return reply(first === undefined ? 1 : 0, USAGE, USER_USAGE);

  return submit(parseSubmit(args), d);
}

/** `overbridge request`. Resolves the exit code. */
export async function requestCommand(args: readonly string[], d: CmdDeps = defaultDeps()): Promise<number> {
  const out = await route(args, d);

  if (out.text) (out.code === 0 ? console.log : console.error)(out.text);

  return out.code;
}
