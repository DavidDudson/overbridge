// The request store: one file per request in <meta>/requests, plus the workspace grants and an audit log. Every change goes
// through one mkdir lock. A request's identity fields are covered by a digest, so an approval binds to exactly what was shown.
import { createHash, randomBytes } from "node:crypto";
import { appendFileSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonBoolean, isJsonObject, isJsonString, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import { argvProblem, WHY_MAX } from "./request-policy";

export const PERMISSION_KIND = "permission";

export enum Status {
  Pending = "pending",
  Running = "running",
  Done = "done",
  Failed = "failed",
  /** The user said no. */
  Denied = "denied",
  Expired = "expired",
  /** The policy refused it at run time. */
  Refused = "refused",
  /** A sudo command: shown to the user, never run. */
  Manual = "manual",
}

export enum Decision {
  Once = "once",
  /** Approved for this workspace: the same argv and folder runs again without asking, while no outside text is in play. */
  Workspace = "workspace",
  /** The root config's request.allow matched. */
  Allowed = "allowed",
}

export interface RequestResult {
  exit: number | null;
  signal?: string;
  timedOut: boolean;
  truncated: boolean;
  output: string;
  ms: number;
}

export interface RequestRecord {
  v: 1;
  id: string;
  argv: string[];
  argvKey: string;
  cwd: string;
  ws: string;
  session?: string;
  turn?: string;
  /** Written by the agent: shown to the user labelled as such, never trusted. */
  why: string;
  tainted: boolean;
  taint: string[];
  createdAt: number;
  expiresAt: number;
  timeoutMs: number;
  status: Status;
  digest: string;
  /** `permission`: a routed permission prompt. Approving it allows the tool call once and runs nothing; `argv` is the tool name and a summary of its input. */
  kind?: typeof PERMISSION_KIND;
  decidedAt?: number;
  decision?: Decision;
  startedAt?: number;
  refusal?: string;
  result?: RequestResult;
}

export interface Limits {
  maxPending: number;
  expiryMs: number;
  maxPerHour: number;
  /** How long a workspace grant lasts. */
  grantMs: number;
}

export interface Grant {
  ws: string;
  argvKey: string;
  cwd: string;
  at: number;
  expiresAt: number;
}

const ID_RE = /^[0-9a-f]{32}$/;
const KEEP_MS = 24 * 3_600_000;
export const HOUR_MS = 3_600_000;

/** How long an argv the user denied stays blocked, for every workspace. */
const BLOCK_MS = HOUR_MS;

/** The window `max-per-hour` counts over. */
const RATE_WINDOW_MS = HOUR_MS;

/** Time past its timeout before a request still marked running is read as failed: its runner is gone. */
const RUNNER_SLACK_MS = 60_000;
const LOCK_WAIT_MS = 5_000;
const LOCK_STALE_MS = 10_000;

const requestsDir = (meta: string): string => join(meta, "requests");

export const argvKeyOf = (argv: readonly string[]): string => createHash("sha256").update(JSON.stringify(argv)).digest("hex");

/** Covers what an approval authorises: the id, the argv, where it runs, for whom and for how long. */
export const digestOf = (r: Pick<RequestRecord, "id" | "argv" | "cwd" | "ws" | "timeoutMs"> & { kind?: string }): string => createHash("sha256").update(JSON.stringify([r.id, r.argv, r.cwd, r.ws, r.timeoutMs, ...(r.kind ? [r.kind] : [])])).digest("hex");

export const isTerminal = (s: Status): boolean => s !== Status.Pending && s !== Status.Running;

/** The status as of now: a pending request past its expiry is expired, and one running long past its timeout is failed (its runner died), whatever the file says. */
export function effectiveStatus(r: RequestRecord, now: number): Status {
  if (r.status === Status.Pending && now >= r.expiresAt) return Status.Expired;

  if (r.status === Status.Running && now >= (r.startedAt ?? r.createdAt) + r.timeoutMs + RUNNER_SLACK_MS) return Status.Failed;

  return r.status;
}

const listOf = (v: JsonValue | undefined): string[] | undefined => (Array.isArray(v) && v.every(isJsonString) ? v : undefined);

function parseResult(o: JsonObject | undefined): RequestResult | undefined {
  if (!o) return undefined;
  const exit = o.exit === null ? null : numberField(o, "exit");
  const output = stringField(o, "output");
  const ms = numberField(o, "ms");

  if (exit === undefined || output === undefined || ms === undefined || !isJsonBoolean(o.timedOut) || !isJsonBoolean(o.truncated)) return undefined;
  const result: RequestResult = { exit, timedOut: o.timedOut, truncated: o.truncated, output, ms };
  const signal = stringField(o, "signal");

  if (signal !== undefined) result.signal = signal;

  return result;
}

/** The text fields every request has. */
function requiredStrings(raw: JsonObject): Pick<RequestRecord, "cwd" | "ws" | "why" | "argvKey" | "digest"> | undefined {
  const [cwd, ws, why, argvKey, digest] = ["cwd", "ws", "why", "argvKey", "digest"].map((k) => stringField(raw, k));

  return cwd === undefined || ws === undefined || why === undefined || argvKey === undefined || digest === undefined ? undefined : { cwd, ws, why, argvKey, digest };
}

/** The time fields every request has. */
function requiredNumbers(raw: JsonObject): Pick<RequestRecord, "createdAt" | "expiresAt" | "timeoutMs"> | undefined {
  const [createdAt, expiresAt, timeoutMs] = ["createdAt", "expiresAt", "timeoutMs"].map((k) => numberField(raw, k));

  return createdAt === undefined || expiresAt === undefined || timeoutMs === undefined ? undefined : { createdAt, expiresAt, timeoutMs };
}

/** The fields every request has, each checked, without its kind or digest. */
function parseCore(raw: JsonObject): RequestRecord | undefined {
  const id = stringField(raw, "id");
  const argv = listOf(raw.argv);
  const taint = listOf(raw.taint);
  const status = Object.values(Status).find((s) => s === raw.status);
  const tainted = isJsonBoolean(raw.tainted) ? raw.tainted : undefined;

  if (id === undefined || !ID_RE.test(id) || argv === undefined || argvProblem(argv) !== undefined || taint === undefined || status === undefined || tainted === undefined) return undefined;
  const strings = requiredStrings(raw);
  const numbers = requiredNumbers(raw);

  if (!strings || !numbers) return undefined;

  return { v: 1, id, argv, tainted, taint, status, ...strings, ...numbers };
}

/** The fields a request may have, copied onto it when present and well formed. */
function applyOptional(record: RequestRecord, raw: JsonObject): void {
  const session = stringField(raw, "session");
  const turn = stringField(raw, "turn");
  const decidedAt = numberField(raw, "decidedAt");
  const startedAt = numberField(raw, "startedAt");
  const refusal = stringField(raw, "refusal");
  const decision = Object.values(Decision).find((d) => d === raw.decision);

  if (session !== undefined) record.session = session;

  if (turn !== undefined) record.turn = turn;

  if (decidedAt !== undefined) record.decidedAt = decidedAt;

  if (startedAt !== undefined) record.startedAt = startedAt;

  if (refusal !== undefined) record.refusal = refusal;

  if (decision !== undefined) record.decision = decision;
  const result = parseResult(objectField(raw, "result"));

  if (result) record.result = result;
}

/** A request from its parsed file: every field checked, and the digest must still match what the file says it authorises. */
function parseRecord(raw: JsonValue): RequestRecord | undefined {
  if (!isJsonObject(raw) || raw.v !== 1) return undefined;
  const record = parseCore(raw);

  if (!record) return undefined;

  if (raw.kind !== undefined) {
    if (raw.kind !== PERMISSION_KIND) return undefined;
    record.kind = PERMISSION_KIND;
  }

  if (record.argvKey !== argvKeyOf(record.argv) || record.digest !== digestOf(record)) return undefined;
  applyOptional(record, raw);

  return record;
}

function lockDir(meta: string): string {
  return join(requestsDir(meta), ".lock");
}

/**
 * Remove a lock a dead process left. It is renamed away first, so of two waiters only one gets it, and put back when the one
 * that was renamed turns out to be a fresh lock another waiter just took.
 */
function breakStale(dir: string) {
  const aside = `${dir}.stale.${process.pid}.${Date.now()}`;

  try {
    if (Date.now() - statSync(dir).mtimeMs <= LOCK_STALE_MS) return;
    renameSync(dir, aside);

    if (Date.now() - statSync(aside).mtimeMs <= LOCK_STALE_MS) {
      renameSync(aside, dir);

      return;
    }

    rmSync(aside, { recursive: true, force: true });
  } catch {
    // gone already, or another waiter has it
  }
}

/** Run `fn` holding the store's lock; a lock older than 10 seconds belongs to a dead process and is broken. */
function locked<T>(meta: string, fn: () => T): T {
  mkdirSync(requestsDir(meta), { recursive: true, mode: 0o700 });
  const dir = lockDir(meta);
  const deadline = Date.now() + LOCK_WAIT_MS;

  for (;;) {
    try {
      mkdirSync(dir);
      break;
    } catch (e) {
      // SAFETY: mkdirSync throws a Node system error, which always carries a code
      if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e;

      breakStale(dir);

      if (Date.now() > deadline) throw new Error(`the request store is locked (${dir}); delete it if no overbridge request is running`);
      Bun.sleepSync(25);
    }
  }

  try {
    return fn();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const fileOf = (meta: string, id: string): string => join(requestsDir(meta), `${id}.json`);

function save(meta: string, record: RequestRecord) {
  const tmp = `${fileOf(meta, record.id)}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(record, null, 2) + "\n", { mode: 0o600 });
  renameSync(tmp, fileOf(meta, record.id));
}

/** One request, or undefined when it does not exist or its file fails validation or its digest (a changed file is never trusted). */
export function readRequest(meta: string, id: string): RequestRecord | undefined {
  if (!ID_RE.test(id)) return undefined;

  try {
    return parseRecord(parseJson(readFileSync(fileOf(meta, id), "utf8")));
  } catch {
    return undefined;
  }
}

/** Every valid request, newest first. */
export function listRequests(meta: string): RequestRecord[] {
  let names: string[];

  try {
    names = readdirSync(requestsDir(meta));
  } catch {
    return [];
  }

  return names
    .filter((n) => n.endsWith(".json") && ID_RE.test(n.slice(0, -5)))
    .flatMap((n) => readRequest(meta, n.slice(0, -5)) ?? [])
    .sort((a, b) => b.createdAt - a.createdAt);
}

/** What an audit line may carry besides the request's own fields. */
export interface AuditExtra {
  reason?: string;
  decision?: Decision;
  exit?: number | null;
  timedOut?: boolean;
}

export function audit(meta: string, event: string, r: Pick<RequestRecord, "id" | "ws"> & Partial<RequestRecord>, now = Date.now(), extra: AuditExtra = {}) {
  try {
    mkdirSync(requestsDir(meta), { recursive: true, mode: 0o700 });
    appendFileSync(join(requestsDir(meta), "audit.jsonl"), JSON.stringify({ at: now, event, id: r.id, ws: r.ws, program: r.argv?.[0], argvKey: r.argvKey, tainted: r.tainted, ...extra }) + "\n", { mode: 0o600 });
  } catch {
    // the audit is best effort; the request's own file is the record
  }
}

export interface NewRequest {
  argv: string[];
  cwd: string;
  ws: string;
  session?: string;
  turn?: string;
  why: string;
  tainted: boolean;
  taint: string[];
  timeoutMs: number;
  /** A sudo command: stored for the user to see, never runnable. */
  manual?: boolean;
  /** A routed permission prompt: no deny block, pending cap or hourly cap applies (the agent is blocked while it waits). */
  kind?: typeof PERMISSION_KIND;
}

export type Created = { ok: true; record: RequestRecord } | { ok: false; reason: string };

/** Clean text for the user to read: no control characters, bounded. */
const cleanText = (text: string, max = WHY_MAX): string => text.replace(/[\x00-\x1f\x7f]+/g, " ").trim().slice(0, max);

/** Why a new request is refused, or undefined when it may be stored; `all` is every stored request. */
function refusalOf(all: readonly RequestRecord[], n: NewRequest, limits: Limits, now: number): string | undefined {
  if (n.kind === PERMISSION_KIND) return undefined;
  const argvKey = argvKeyOf(n.argv);
  const denied = all.find((r) => r.kind === undefined && r.argvKey === argvKey && r.status === Status.Denied && now - (r.decidedAt ?? r.createdAt) < BLOCK_MS);

  if (denied) return `the user denied this exact command ${Math.max(1, Math.round((now - (denied.decidedAt ?? denied.createdAt)) / 60_000))} minute(s) ago; it is blocked for an hour`;
  const mine = all.filter((r) => r.ws === n.ws && r.kind === undefined);

  if (mine.filter((r) => effectiveStatus(r, now) === Status.Pending).length >= limits.maxPending) return `this workspace already has ${limits.maxPending} pending requests: wait for the user to decide them`;

  if (mine.filter((r) => now - r.createdAt < RATE_WINDOW_MS).length >= limits.maxPerHour) return `this workspace has made ${limits.maxPerHour} requests in the last hour`;

  return undefined;
}

/** A new pending (or manual) request for `n`, with its digest. */
function newRecord(n: NewRequest, limits: Limits, now: number): RequestRecord {
  const id = randomBytes(16).toString("hex");
  const base: Parameters<typeof digestOf>[0] = { id, argv: n.argv, cwd: n.cwd, ws: n.ws, timeoutMs: n.timeoutMs };

  if (n.kind === PERMISSION_KIND) base.kind = PERMISSION_KIND;

  const record: RequestRecord = {
    v: 1,
    id,
    argv: n.argv,
    argvKey: argvKeyOf(n.argv),
    cwd: n.cwd,
    ws: n.ws,
    why: cleanText(n.why),
    tainted: n.tainted,
    taint: n.taint,
    createdAt: now,
    expiresAt: now + limits.expiryMs,
    timeoutMs: n.timeoutMs,
    status: n.manual ? Status.Manual : Status.Pending,
    digest: digestOf(base),
  };

  if (n.kind === PERMISSION_KIND) record.kind = PERMISSION_KIND;

  if (n.session) record.session = n.session;

  if (n.turn) record.turn = n.turn;

  return record;
}

/**
 * Store a request, or say why not: more than `maxPending` pending for the workspace, more than `maxPerHour` in the last hour,
 * or the same argv denied within the last hour (by anyone). Old finished requests are removed.
 */
export function createRequest(meta: string, n: NewRequest, limits: Limits, now = Date.now()): Created {
  return locked(meta, () => {
    const all = listRequests(meta);

    for (const r of all) if (isTerminal(effectiveStatus(r, now)) && now - r.createdAt > KEEP_MS) rmSync(fileOf(meta, r.id), { force: true });
    const reason = refusalOf(all, n, limits, now);

    if (reason !== undefined) return { ok: false, reason };
    const record = newRecord(n, limits, now);

    save(meta, record);
    audit(meta, n.manual ? "manual" : "created", record, now);

    return { ok: true, record };
  });
}

/**
 * Move a request from one of `from` to a new state with `patch`. Undefined when it is gone, in another state, or pending and
 * past its expiry (which is then recorded as expired). Two deciders cannot both win: the check and the write share the lock.
 */
export function transition(meta: string, id: string, from: readonly Status[], patch: Partial<RequestRecord>, now = Date.now()): RequestRecord | undefined {
  return locked(meta, () => {
    const r = readRequest(meta, id);

    if (!r) return undefined;

    if (effectiveStatus(r, now) === Status.Expired && r.status === Status.Pending) {
      save(meta, { ...r, status: Status.Expired });
      audit(meta, "expired", r, now);

      return undefined;
    }

    if (!from.includes(r.status)) return undefined;
    const next: RequestRecord = { ...r, ...patch, id: r.id, argv: r.argv, argvKey: r.argvKey, cwd: r.cwd, ws: r.ws, digest: r.digest, timeoutMs: r.timeoutMs };
    save(meta, next);

    return next;
  });
}

const grantsFile = (meta: string): string => join(requestsDir(meta), "grants.json");

function parseGrant(o: JsonValue): Grant | undefined {
  if (!isJsonObject(o)) return undefined;
  const [ws, argvKey, cwd] = ["ws", "argvKey", "cwd"].map((k) => stringField(o, k));
  const at = numberField(o, "at");
  const expiresAt = numberField(o, "expiresAt");

  return ws === undefined || argvKey === undefined || cwd === undefined || at === undefined || expiresAt === undefined ? undefined : { ws, argvKey, cwd, at, expiresAt };
}

function readGrantList(meta: string): Grant[] {
  try {
    const raw = parseJson(readFileSync(grantsFile(meta), "utf8"));

    return Array.isArray(raw) ? raw.flatMap((g) => parseGrant(g) ?? []) : [];
  } catch {
    return [];
  }
}

function writeGrants(meta: string, grants: Grant[]) {
  const tmp = `${grantsFile(meta)}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(grants, null, 2) + "\n", { mode: 0o600 });
  renameSync(tmp, grantsFile(meta));
}

/** The grants still in force. */
export const listGrants = (meta: string, now = Date.now()): Grant[] => readGrantList(meta).filter((g) => g.expiresAt > now);

export function addGrant(meta: string, g: Omit<Grant, "at" | "expiresAt">, limits: Pick<Limits, "grantMs">, now = Date.now()) {
  locked(meta, () => writeGrants(meta, [...listGrants(meta, now).filter((x) => !(x.ws === g.ws && x.argvKey === g.argvKey && x.cwd === g.cwd)), { ...g, at: now, expiresAt: now + limits.grantMs }]));
}

/** Drop every grant of `ws` (or only `argvKey`'s); returns how many went. */
export function revokeGrants(meta: string, ws: string, argvKey?: string, now = Date.now()): number {
  return locked(meta, () => {
    const all = listGrants(meta, now);
    const kept = all.filter((g) => !(g.ws === ws && (argvKey === undefined || g.argvKey === argvKey)));
    writeGrants(meta, kept);

    return all.length - kept.length;
  });
}

export const findGrant = (meta: string, ws: string, argvKey: string, cwd: string, now = Date.now()): Grant | undefined => listGrants(meta, now).find((g) => g.ws === ws && g.argvKey === argvKey && g.cwd === cwd);
