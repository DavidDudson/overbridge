// The trusted runner: runs a stored request's argv with no shell, a scrubbed environment, a validated folder, a timeout and capped,
// redacted output. It runs in the process of whoever approved (the user's terminal or pane), never in the agent's, except for a
// request the user already allowed in config or granted to the workspace. It judges the request again at run time and trusts
// nothing in the file but what its digest covers.
import { accessSync, constants, statSync } from "node:fs";
import { basename, isAbsolute, join } from "node:path";
import { NAME_RE } from "./paths";
import { classify, type PolicyCtx, within } from "./request-policy";
import { type HistoryWriter, requestEvent, writeHistory } from "./request-history";
import { redactOutput } from "./request-redact";
import { addGrant, audit, argvKeyOf, Decision, effectiveStatus, type Limits, PERMISSION_KIND, readRequest, type RequestRecord, type RequestResult, Status, transition } from "./request-store";

export interface RunDeps {
  root: string;
  meta: string;
  home: string;
  env: Readonly<Record<string, string | undefined>>;
  /** Resolves symlinks (`realPath`). */
  real: (p: string) => string;
  now: () => number;
  /** Variable names the root config lets through the scrub (`request.env`). */
  passEnv: readonly string[];
  outputBytes: number;
  limits: Limits;
  /** The names of the repository's own config keys (replaced in tests). */
  configKeys?: (git: string, cwd: string, env: RequestEnv) => string[];
  /** Where decisions and outcomes are recorded (the workspace's history). */
  history?: HistoryWriter;
  /** Replaces the process spawn in tests. */
  exec?: (input: ExecInput) => Promise<RequestResult>;
}

/** The environment of a request's process. */
export type RequestEnv = Record<string, string>;

export interface ExecInput {
  /** The real file to run. */
  program: string;
  /** What it is called as: a multi-call binary (coreutils) dispatches on it. */
  name: string;
  args: string[];
  cwd: string;
  env: RequestEnv;
  timeoutMs: number;
  outputBytes: number;
}

const isFile = (p: string): boolean => {
  try {
    accessSync(p, constants.X_OK);

    return statSync(p).isFile();
  } catch {
    return false;
  }
};

const isDir = (p: string): boolean => {
  try {
    return statSync(p).isDirectory();
  } catch {
    return false;
  }
};

/** PATH entries that are absolute and outside the workspaces. */
export const safePath = (path: string | undefined, root: string): string[] => (path ?? "").split(":").filter((d) => isAbsolute(d) && !within(d, root));

/** The real file `name` runs: an absolute path, or the first executable on `dirs`. A relative path with a slash never resolves. */
export function resolveProgram(name: string, dirs: readonly string[], real: (p: string) => string): string | undefined {
  if (name.includes("/")) return isAbsolute(name) && isFile(name) ? real(name) : undefined;

  for (const dir of dirs) {
    const candidate = join(dir, name);

    if (isFile(candidate)) return real(candidate);
  }

  return undefined;
}

const KEEP = ["HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TZ"];

/** Git settings that run a program, forced off through GIT_CONFIG_* so the repository's own config cannot set them. */
const GIT_HARDENING: [string, string][] = [
  ["core.fsmonitor", "false"],
  ["core.hooksPath", "/dev/null"],
  ["core.pager", "cat"],
  ["core.sshCommand", "ssh"],
  ["core.askPass", ""],
  ["diff.external", ""],
  ["gpg.program", "gpg"],
  ["protocol.ext.allow", "never"],
  ["credential.helper", ""],
  ["core.alternateRefsCommand", ""],
  ["core.editor", "true"],
  ["sequence.editor", "true"],
];

/** The environment a request runs in: a few identity variables, a PATH without workspace folders, and nothing else the approver's shell holds. */
export function scrubbedEnv(deps: Pick<RunDeps, "env" | "root" | "meta" | "passEnv">, ws: string) {
  const out: RequestEnv = {};

  for (const key of [...KEEP, ...deps.passEnv]) {
    const value = deps.env[key];

    if (value !== undefined) out[key] = value;
  }

  out.PATH = safePath(deps.env.PATH, deps.root).join(":");
  out.TMPDIR = join(deps.meta, "tmp", ws);
  out.TERM = "dumb";
  out.NO_COLOR = "1";
  out.GIT_TERMINAL_PROMPT = "0";
  out.GIT_PAGER = "cat";
  out.GIT_EDITOR = "true";
  out.GIT_CONFIG_NOSYSTEM = "1";
  out.PAGER = "cat";
  out.GIT_CONFIG_COUNT = String(GIT_HARDENING.length);

  for (const [i, [key, value]] of GIT_HARDENING.entries()) {
    out[`GIT_CONFIG_KEY_${i}`] = key;
    out[`GIT_CONFIG_VALUE_${i}`] = value;
  }

  return out;
}

export function policyCtx(rec: Pick<RequestRecord, "ws" | "cwd">, deps: Pick<RunDeps, "root" | "meta" | "home" | "real">, resolved?: string): PolicyCtx {
  const ctx: PolicyCtx = { home: deps.home, root: deps.root, meta: deps.meta, ws: rec.ws, wsDir: deps.real(join(deps.root, rec.ws)), tmp: join(deps.meta, "tmp", rec.ws), cwd: rec.cwd, real: deps.real };

  if (resolved) ctx.resolved = resolved;

  return ctx;
}

export type Plan = { ok: true; program: string } | { ok: false; kind: "deny" | "manual"; reason: string };

/** Repository config keys that run a program under an ordinary `git status`, `diff`, `add` or `fetch`: the agent can write them. */
const GIT_RUNNING_KEY = /^(?:filter\..+\.(?:clean|smudge|process)|diff\..+\.(?:textconv|command)|merge\..+\.(?:driver|recursive)|credential\..*helper|core\.alternaterefscommand|remote\..+\.(?:uploadpack|receivepack|vcs)|submodule\..+\.update|include\.path|includeif\..+\.path)$/i;

const localConfigKeys = (git: string, cwd: string, env: RequestEnv): string[] =>
  ["--local", "--worktree"].flatMap((scope) => {
    const out = Bun.spawnSync({ cmd: [git, "config", scope, "--list", "--name-only"], cwd, env, stdin: "ignore", stdout: "pipe", stderr: "ignore" });

    return out.exitCode === 0 ? out.stdout.toString().split("\n") : [];
  });

/** Everything that must still hold when a request is about to run: the workspace, a folder inside it, a program that exists and the deny list. */
export function preflight(rec: RequestRecord, deps: RunDeps): Plan {
  if (!NAME_RE.test(rec.ws)) return { ok: false, kind: "deny", reason: "the workspace name is not valid" };
  const wsDir = deps.real(join(deps.root, rec.ws));

  if (!isDir(wsDir)) return { ok: false, kind: "deny", reason: `workspace ${rec.ws} no longer exists` };

  if (deps.real(rec.cwd) !== rec.cwd || !within(rec.cwd, wsDir) || !isDir(rec.cwd)) return { ok: false, kind: "deny", reason: `the folder ${rec.cwd} is not inside workspace ${rec.ws}` };
  const program = resolveProgram(rec.argv[0]!, safePath(deps.env.PATH, deps.root), deps.real);

  if (!program) return { ok: false, kind: "deny", reason: `${rec.argv[0]} is not an executable on a safe PATH` };
  const verdict = classify(rec.argv, policyCtx(rec, deps, program));

  if (verdict.kind === "ok" && basename(program) === "git") {
    const bad = (deps.configKeys ?? localConfigKeys)(program, rec.cwd, scrubbedEnv(deps, rec.ws)).find((k) => GIT_RUNNING_KEY.test(k));

    if (bad) return { ok: false, kind: "deny", reason: `this repository's own git config sets ${bad}, which runs a program: the user must look at it first` };
  }

  return verdict.kind === "ok" ? { ok: true, program } : { ok: false, kind: verdict.kind, reason: verdict.reason };
}

/** How long output may still arrive after the command exits. */
const DRAIN_GRACE_MS = 2000;

/** Bytes read past the cap, so redaction sees a secret that straddles it. */
const OVERLAP_BYTES = 512;

/** Spawn `program` with no shell in its own process group; kill the group on timeout and when the command exits. */
export async function execute(input: ExecInput): Promise<RequestResult> {
  const started = Date.now();
  const chunks: Uint8Array[] = [];
  let size = 0;
  let truncated = false;
  let timedOut = false;

  const child = Bun.spawn({ cmd: [input.program, ...input.args], argv0: input.name, cwd: input.cwd, env: input.env, stdin: "ignore", stdout: "pipe", stderr: "pipe", detached: true });

  const killGroup = () => {
    try {
      process.kill(-child.pid, "SIGKILL");
    } catch {
      // already gone
    }
  };

  const timer = setTimeout(() => {
    timedOut = true;
    killGroup();
  }, input.timeoutMs);

  const drain = async (stream: ReadableStream<Uint8Array>) => {
    for await (const chunk of stream) {
      const room = input.outputBytes + OVERLAP_BYTES - size;

      if (room > 0) {
        const take = chunk.subarray(0, room);
        chunks.push(take);
        size += take.length;

        if (take.length < chunk.length) truncated = true;
      } else truncated = true;
    }
  };

  const draining = Promise.all([drain(child.stdout), drain(child.stderr)]);
  const exit = await child.exited;

  clearTimeout(timer);
  killGroup();

  // a descendant that left the group can hold the pipes open for good: wait a moment, then stop reading
  let grace: ReturnType<typeof setTimeout> | undefined;
  const gone = new Promise<"late">((resolve) => (grace = setTimeout(() => resolve("late"), DRAIN_GRACE_MS)));

  if ((await Promise.race([draining.then(() => "done" as const), gone])) === "late") {
    truncated = true;
    child.stdout.cancel().catch(() => undefined);
    child.stderr.cancel().catch(() => undefined);
  }

  clearTimeout(grace);

  // redact the whole capture, then cut: a secret that straddles the cap must not leave as a prefix
  const bytes = Buffer.from(redactOutput(Buffer.concat(chunks).toString("utf8")));

  if (bytes.length > input.outputBytes) truncated = true;
  const result: RequestResult = { exit: timedOut ? null : exit, timedOut, truncated, output: bytes.subarray(0, input.outputBytes).toString("utf8"), ms: Date.now() - started };

  if (child.signalCode) result.signal = String(child.signalCode);

  return result;
}

export type Outcome = { ok: true; record: RequestRecord } | { ok: false; reason: string };

/** Run a pending request now under `decision`: judge it again, mark it running, execute, record the result. */
export async function runNow(rec: RequestRecord, decision: Decision, deps: RunDeps): Promise<Outcome> {
  const now = deps.now();
  const plan = preflight(rec, deps);

  if (!plan.ok) {
    transition(deps.meta, rec.id, [Status.Pending], { status: plan.kind === "manual" ? Status.Manual : Status.Refused, refusal: plan.reason, decidedAt: now }, now);
    audit(deps.meta, "refused", rec, now, { reason: plan.reason });
    (deps.history ?? writeHistory)(rec.ws, requestEvent({ ...rec, decision }, "refused", now));

    return { ok: false, reason: plan.reason };
  }

  const running = transition(deps.meta, rec.id, [Status.Pending], { status: Status.Running, decision, decidedAt: now, startedAt: now }, now);

  if (!running) return { ok: false, reason: "the request is no longer pending (decided, expired or removed)" };
  audit(deps.meta, "running", running, now, { decision });
  (deps.history ?? writeHistory)(rec.ws, requestEvent({ ...running, decision }, "approved", now));
  let result: RequestResult;

  try {
    result = await (deps.exec ?? execute)({ program: plan.program, name: basename(rec.argv[0]!), args: rec.argv.slice(1), cwd: rec.cwd, env: scrubbedEnv(deps, rec.ws), timeoutMs: rec.timeoutMs, outputBytes: deps.outputBytes });
  } catch (e) {
    result = { exit: null, timedOut: false, truncated: false, output: `could not start: ${e instanceof Error ? e.message : String(e)}`, ms: 0 };
  }

  // whatever ran it, nothing leaves unredacted or past the cap
  result = { ...result, output: redactOutput(result.output).slice(0, deps.outputBytes) };
  const done = transition(deps.meta, rec.id, [Status.Running], { status: result.exit === 0 ? Status.Done : Status.Failed, result }, deps.now());
  audit(deps.meta, result.exit === 0 ? "done" : "failed", running, deps.now(), { exit: result.exit, timedOut: result.timedOut });
  (deps.history ?? writeHistory)(rec.ws, requestEvent({ ...running, decision }, "ran", deps.now(), result));

  return done ? { ok: true, record: done } : { ok: false, reason: "the request vanished while it ran" };
}

/**
 * The user's approval. `digest` is what they were shown: if the file no longer matches it, nothing runs. A tainted request
 * is approved once only: a standing grant would let injected text repeat. Judged again here, so a changed deny list or a
 * swapped folder cannot ride an old click.
 */
export async function approve(id: string, scope: Decision.Once | Decision.Workspace, digest: string, deps: RunDeps): Promise<Outcome> {
  const rec = readRequest(deps.meta, id);

  if (!rec) return { ok: false, reason: "no such request (or its file changed)" };

  if (rec.digest !== digest) return { ok: false, reason: "the request changed since it was shown: look again" };

  if (effectiveStatus(rec, deps.now()) !== Status.Pending) return { ok: false, reason: `the request is ${effectiveStatus(rec, deps.now())}` };

  if (scope === Decision.Workspace && rec.tainted) return { ok: false, reason: "a tainted request can only be approved once" };

  if (rec.kind === PERMISSION_KIND) return allowPrompt(rec, scope, deps);
  const out = await runNow(rec, scope, deps);

  if (out.ok && scope === Decision.Workspace) {
    try {
      addGrant(deps.meta, { ws: rec.ws, argvKey: argvKeyOf(rec.argv), cwd: rec.cwd }, deps.limits, deps.now());
    } catch (e) {
      // the command already ran: keep its result, and say the grant is missing
      audit(deps.meta, "grant-failed", rec, deps.now(), { reason: e instanceof Error ? e.message : String(e) });
    }
  }

  return out;
}

/** A routed permission prompt is allowed once: nothing runs here, the waiting hook reads the decision and tells the agent's Claude. No standing grant. */
function allowPrompt(rec: RequestRecord, scope: Decision.Once | Decision.Workspace, deps: RunDeps): Outcome {
  if (scope === Decision.Workspace) return { ok: false, reason: "a permission prompt can only be allowed once" };
  const now = deps.now();
  const done = transition(deps.meta, rec.id, [Status.Pending], { status: Status.Done, decision: Decision.Once, decidedAt: now }, now);

  if (!done) return { ok: false, reason: "the prompt is no longer pending (decided, expired or removed)" };
  audit(deps.meta, "allowed", done, now);
  (deps.history ?? writeHistory)(rec.ws, requestEvent({ ...done, decision: Decision.Once }, "approved", now));

  return { ok: true, record: done };
}

export function deny(id: string, digest: string, deps: Pick<RunDeps, "meta" | "now" | "history">): Outcome {
  const rec = readRequest(deps.meta, id);

  if (!rec || rec.digest !== digest) return { ok: false, reason: "no such request (or it changed since it was shown)" };
  const now = deps.now();
  const next = transition(deps.meta, id, [Status.Pending, Status.Manual], { status: Status.Denied, decidedAt: now }, now);

  if (!next) return { ok: false, reason: `the request is ${effectiveStatus(rec, now)}` };
  audit(deps.meta, "denied", next, now);
  (deps.history ?? writeHistory)(next.ws, requestEvent(next, "denied", now));

  return { ok: true, record: next };
}
