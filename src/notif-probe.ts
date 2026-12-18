import { isJsonObject, type JsonValue, objectField, parseJson, stringField } from "./json";
import type { RunResult } from "./util";

/**
 * A free read of whether anything moved on the PRs you follow: `GET /notifications` with `If-None-Match` and
 * `If-Modified-Since`. A 304 costs no rate-limit points (REST budget, not GraphQL). Pure over an injected runner; the
 * refresh keeps its old full read as the fallback for every outcome that is not a clear answer.
 */

/** Notifications asked for per call; a full page may hide more, so it counts as a change. */
export const NOTIFS_PER_PAGE = 50;

/** Longest a server's `X-Poll-Interval` is believed, so a bad header cannot silence the probe for long. */
export const MAX_POLL_SECONDS = 300;

/** Poll interval used when the reply names none. */
export const DEFAULT_POLL_SECONDS = 60;

/** What the probe remembers between calls. */
export interface NotifState {
  etag?: string;
  lastModified?: string;
  /** Not before this (ms since epoch): GitHub's `X-Poll-Interval`. */
  nextAt: number;
  /** After a failed call, no call before this: the old probe runs meanwhile, so a token without the scope costs no `gh` spawn per refresh. */
  retryAt: number;
  /** When a real (GraphQL) probe last ran: a quiet notification feed cannot hide a silent CI change for ever. */
  realAt: number;
  /** `slug#number` -> the `updated_at` of its newest notification already acted on. */
  seen: Record<string, string>;
}

export const emptyNotifState = (): NotifState => ({ nextAt: 0, retryAt: 0, realAt: 0, seen: {} });

export type NotifAnswer = { kind: "unchanged"; state: NotifState } | { kind: "changed"; state: NotifState; prs: string[] };

export type NotifVerdict = NotifAnswer | { kind: "unusable"; reason: string };

/** The command for one conditional read. */
export function notifCommand(state: NotifState): string[] {
  const cmd = ["gh", "api", "--include", `notifications?per_page=${NOTIFS_PER_PAGE}`];

  if (state.etag) cmd.push("-H", `If-None-Match: ${state.etag}`);

  if (state.lastModified) cmd.push("-H", `If-Modified-Since: ${state.lastModified}`);

  return cmd;
}

interface Reply {
  status: number;
  headers: Map<string, string>;
  body: string;
}

/** Split `gh api --include` output into status line, lower-cased headers and body. */
function parseReply(out: string): Reply | undefined {
  const text = out.replace(/\r/g, "");
  const cut = text.indexOf("\n\n");
  const head = (cut < 0 ? text : text.slice(0, cut)).split("\n");
  const status = /^HTTP\/\S+\s+(\d{3})/.exec(head[0] ?? "")?.[1];

  if (!status) return undefined;

  const headers = new Map<string, string>();

  for (const line of head.slice(1)) {
    const i = line.indexOf(":");

    if (i > 0) headers.set(line.slice(0, i).trim().toLowerCase(), line.slice(i + 1).trim());
  }

  return { status: Number(status), headers, body: cut < 0 ? "" : text.slice(cut + 2) };
}

const pollMs = (h: Map<string, string>): number => {
  const n = Number(h.get("x-poll-interval"));

  return Math.min(MAX_POLL_SECONDS, Number.isFinite(n) && n > 0 ? n : DEFAULT_POLL_SECONDS) * 1000;
};

const prKey = (repo: string, subjectUrl: string): string | undefined => {
  const n = /\/pulls\/(\d+)$/.exec(subjectUrl)?.[1];

  return n ? `${repo.toLowerCase()}#${n}` : undefined;
};

/** The `slug#number` of each PR url (`https://github.com/o/r/pull/1`), lower-cased. */
export function watchedKeys(urls: readonly string[]): Set<string> {
  return new Set(urls.flatMap((u) => {
    const m = /github\.com\/([^/]+\/[^/]+)\/pull\/(\d+)/.exec(u);

    return m ? [`${m[1]!.toLowerCase()}#${m[2]}`] : [];
  }));
}

/**
 * Judge one reply. A 304 is unchanged. A 200 is changed only when a watched PR has a notification newer than the one
 * already acted on (reading a notification in the browser moves the feed's validators but not these), or the page is full.
 * Anything else, a failed call included, is unusable and the caller reads in full.
 */
export function judgeNotifs(r: RunResult, state: NotifState, watched: ReadonlySet<string>, now: number): NotifVerdict {
  const reply = parseReply(r.stdout);

  if (!reply) return { kind: "unusable", reason: (r.stderr || r.stdout).trim().split("\n")[0] || `exit ${r.code}` };

  // `seen` keeps only PRs still watched, so it cannot grow for ever
  const next: NotifState = { ...state, nextAt: now + pollMs(reply.headers), seen: Object.fromEntries(Object.entries(state.seen).filter(([k]) => watched.has(k))) };

  if (reply.status === 304) return { kind: "unchanged", state: next };

  if (reply.status !== 200) return { kind: "unusable", reason: `HTTP ${reply.status}` };

  const parsed = parseList(reply.body);

  if (!parsed.ok) return { kind: "unusable", reason: parsed.reason };

  const body = parsed.list;

  next.etag = reply.headers.get("etag") ?? undefined;
  next.lastModified = reply.headers.get("last-modified") ?? undefined;

  const prs = newerPrs(body, state, next, watched);
  const full = body.length >= NOTIFS_PER_PAGE;

  return prs.size || full ? { kind: "changed", state: next, prs: [...prs] } : { kind: "unchanged", state: next };
}

/** The reply body as a list, or the reason it is not one. */
function parseList(text: string): { ok: true; list: JsonValue[] } | { ok: false; reason: string } {
  let body: JsonValue;

  try {
    body = parseJson(text);
  } catch {
    return { ok: false, reason: "notifications reply was not JSON" };
  }

  return Array.isArray(body) ? { ok: true, list: body } : { ok: false, reason: "notifications reply was not a list" };
}

/** The watched PRs with a notification newer than the one already acted on; `next.seen` takes the newest time of each. */
function newerPrs(body: readonly JsonValue[], state: NotifState, next: NotifState, watched: ReadonlySet<string>): Set<string> {
  const prs = new Set<string>();

  for (const n of body) {
    if (!isJsonObject(n)) continue;

    const subject = objectField(n, "subject");
    const repo = stringField(objectField(n, "repository") ?? {}, "full_name");
    const key = subject && repo ? prKey(repo, stringField(subject, "url") ?? "") : undefined;
    const at = stringField(n, "updated_at") ?? "";

    if (!key || !watched.has(key) || at <= (state.seen[key] ?? "")) continue;

    prs.add(key);

    if (at > (next.seen[key] ?? "")) next.seen[key] = at;
  }

  return prs;
}

/** One conditional read: skipped while `X-Poll-Interval` has not elapsed. Never throws. */
export function probeNotifs(state: NotifState, watched: ReadonlySet<string>, runner: (cmd: string[]) => RunResult, now: number): NotifVerdict {
  if (now < state.nextAt) return { kind: "unchanged", state };

  try {
    return judgeNotifs(runner(notifCommand(state)), state, watched, now);
  } catch (e) {
    return { kind: "unusable", reason: e instanceof Error ? e.message : String(e) };
  }
}

/** May the cached rows stand: the feed is quiet, and a real probe ran within `reconcileMs`. */
export const isQuiet = (v: NotifAnswer, state: NotifState, now: number, reconcileMs: number): boolean =>
  v.kind === "unchanged" && now - state.realAt < reconcileMs;
