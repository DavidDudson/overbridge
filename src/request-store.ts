// Read-only: the Rust store (`ob-request`) writes requests; this reads them for the sidebar badge and the watch digest.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { isJsonBoolean, isJsonObject, isJsonString, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";

const PERMISSION_KIND = "permission";

export enum Status {
  Pending = "pending",
  Running = "running",
  Failed = "failed",
  Expired = "expired",
  /** A sudo command: shown to the user, never run. */
  Manual = "manual",
}

enum Decision {
  Once = "once",
  /** Approved for this workspace: the same argv and folder runs again without asking, while no outside text is in play. */
  Workspace = "workspace",
  /** The root config's request.allow matched. */
  Allowed = "allowed",
}

interface RequestResult {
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

const ID_RE = /^[0-9a-f]{32}$/;

/** Time past its timeout before a request still marked running is read as failed: its runner is gone. */
const RUNNER_SLACK_MS = 60_000;

const requestsDir = (meta: string): string => join(meta, "requests");

/** Covers what an approval authorises: the id, the argv, where it runs, for whom and for how long. */
const argvKeyOf = (argv: readonly string[]): string => createHash("sha256").update(JSON.stringify(argv)).digest("hex");

/** Covers what an approval authorises: the id, the argv, where it runs, for whom and for how long. */
const digestOf = (r: Pick<RequestRecord, "id" | "argv" | "cwd" | "ws" | "timeoutMs"> & { kind?: string }): string => createHash("sha256").update(JSON.stringify([r.id, r.argv, r.cwd, r.ws, r.timeoutMs, ...(r.kind ? [r.kind] : [])])).digest("hex");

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

  if (id === undefined || !ID_RE.test(id) || argv === undefined || taint === undefined || status === undefined || tainted === undefined) return undefined;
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

const fileOf = (meta: string, id: string): string => join(requestsDir(meta), `${id}.json`);

/** One request, or undefined when it does not exist or its file fails validation or its digest (a changed file is never trusted). */
function readRequest(meta: string, id: string): RequestRecord | undefined {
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

