import { isJsonObject, isJsonString, objectField, parseJson, stringField } from "./json";
import type { PrListKind } from "./prlist-data";
import { call, startServer } from "./server-net";

/**
 * Calls the pane and the sweep make to the server. Each resolves `undefined` when the server cannot be used (none
 * running, a version mismatch, an unknown workspace), and the caller then runs the work itself.
 */

/** A refresh waits on `gh`; this is over two server worker timeouts (a forced call waits for a running fetch, then runs its own), so a slow refresh is not run twice. */
const REFRESH_TIMEOUT_MS = 270_000;

export interface ServerRefresh {
  ws: string;
  /** How the server answered: `fresh`, `shared`, `hit` or `stale`. */
  served: string;
  /** Set when the refresh failed: the server tried, so the caller must not hit `gh` again on its own. */
  error?: string;
}

/** Refresh `ws`'s top cache through the server and wait for it; the server writes the same `top/<ws>.json`. */
export async function serverRefresh(ws: string, o: { force?: boolean; sock?: string; start?: boolean } = {}): Promise<ServerRefresh | undefined> {
  const r = await call("POST", `/refresh/top/${encodeURIComponent(ws)}${o.force ? "?force=1" : ""}`, { timeoutMs: REFRESH_TIMEOUT_MS, sock: o.sock });

  if (!r && o.start !== false) startServer();

  // 502 is a refresh that failed on the server: its backoff applies, so a fallback `gh` storm would defeat it
  if (!r || (r.status !== 200 && r.status !== 502)) return undefined;

  try {
    const body = parseJson(r.body);
    const reply = isJsonObject(body) ? body : {};
    const result: ServerRefresh = { ws, served: stringField(reply, "served") ?? "failed" };
    const error = stringField(reply, "error");

    if (error) result.error = error;

    return result;
  } catch {
    return undefined;
  }
}

/** Refresh several workspaces through the server together; it caps how many run at once. Resolves the ones it could not take. */
export async function serverRefreshAll(workspaces: string[], o: { sock?: string; start?: boolean } = {}): Promise<string[]> {
  const results = await Promise.all(workspaces.map(async (ws) => ((await serverRefresh(ws, o)) ? undefined : ws)));

  return results.filter((ws): ws is string => ws !== undefined);
}

/** Ask the server to rebuild `perf.json` (every perf view) and wait for it; false when the server cannot be used, so the pane computes the views itself. */
export async function serverRefreshPerf(o: { force?: boolean; sock?: string; start?: boolean } = {}): Promise<boolean> {
  const r = await call("POST", `/refresh/perf${o.force ? "?force=1" : ""}`, { timeoutMs: 30_000, sock: o.sock });

  if (!r && o.start !== false) startServer();

  return r?.status === 200;
}

/** Planning plus the board reads, four at a time with 60 s each: far past a normal run, so a slow queue is waited out instead of repeated in a child. */
const WORKLIST_TIMEOUT_MS = 10 * 60_000;

/**
 * Refresh the work list through the server and wait for it; it writes the same `worklist.json`. Resolves `undefined` when
 * the server cannot be used, so the pane runs `overbridge worklist refresh` in a child instead.
 */
export async function serverRefreshWorklist(o: { force?: boolean; sock?: string; start?: boolean } = {}): Promise<{ ok: boolean; error: string } | undefined> {
  const r = await call("POST", `/refresh/worklist${o.force ? "?force=1" : ""}`, { timeoutMs: WORKLIST_TIMEOUT_MS, sock: o.sock });

  if (!r && o.start !== false) startServer();

  if (!r || (r.status !== 200 && r.status !== 502)) return undefined;

  try {
    const body = parseJson(r.body);

    return { ok: r.status === 200, error: (isJsonObject(body) ? stringField(body, "error") : undefined) ?? "" };
  } catch {
    return undefined;
  }
}

/** A PR list read (a probe, then maybe the full search) is a few `gh` calls of 30 s at most each. */
const PRLIST_TIMEOUT_MS = 3 * 60_000;

/**
 * Refresh a PR list (`prs`, `reviews`) through the server and wait for it; it writes the same `prlist-<kind>.json`. Resolves
 * `undefined` when the server cannot be used, so the pane runs `overbridge <kind> refresh` in a child instead.
 */
export async function serverRefreshPrList(kind: PrListKind, o: { force?: boolean; sock?: string; start?: boolean } = {}): Promise<{ ok: boolean; error: string } | undefined> {
  const r = await call("POST", `/refresh/prlist/${kind}${o.force ? "?force=1" : ""}`, { timeoutMs: PRLIST_TIMEOUT_MS, sock: o.sock });

  if (!r && o.start !== false) startServer();

  if (!r || (r.status !== 200 && r.status !== 502)) return undefined;

  try {
    const body = parseJson(r.body);

    const error = (isJsonObject(body) ? stringField(body, "error") : undefined) ?? "";

    // a stale list served over a failed read (a rate-limit pause) is not ok: the pane shows why
    return { ok: r.status === 200 && error === "", error };
  } catch {
    return undefined;
  }
}

/** A mention scan of a few hundred URLs is a page of `gh` reads per 20 of them, 30 s at most each. */
const SCAN_TIMEOUT_MS = 3 * 60_000;

/**
 * Scan `urls` for the newest mention of the user through the server (`POST /refresh/silence`, answered by obd only; the TS server
 * answers 404). Resolves the mentions by URL, or an Error when the server tried and the scan failed (its rate pause or GitHub's
 * reply), so the caller does not hit `gh` on top of it. Resolves `undefined` when the server cannot be used.
 */
export async function serverScanMentions(urls: readonly string[], o: { force?: boolean; sock?: string; start?: boolean } = {}): Promise<Map<string, string> | Error | undefined> {
  const r = await call("POST", "/refresh/silence", { timeoutMs: SCAN_TIMEOUT_MS, sock: o.sock, body: JSON.stringify({ urls, force: o.force === true }) });

  if (!r && o.start !== false) startServer();

  if (!r || (r.status !== 200 && r.status !== 502)) return undefined;

  try {
    const body = parseJson(r.body);
    const reply = isJsonObject(body) ? body : {};

    if (r.status === 502) {
      // only the route's own failure carries `scanned: false`; the daemon proxy's 502 (the upstream is down) means no scan ran
      return reply.scanned === false ? new Error(stringField(reply, "error") ?? "the server could not scan for mentions") : undefined;
    }

    const mentions = objectField(reply, "mentions");

    return mentions ? new Map(Object.entries(mentions).flatMap(([url, at]) => (isJsonString(at) ? [[url, at] as const] : []))) : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Whether the server runs the merged-PR sweep on its own timer. Asking also starts a server that is down (throttled), and counts as
 * a request, so the server stays up while a sidebar is open. False means the sidebar sweeps itself.
 */
export async function serverOwnsSweep(o: { sock?: string; start?: boolean } = {}): Promise<boolean> {
  const r = await call("GET", "/sweep", { timeoutMs: 5_000, sock: o.sock });

  if (!r && o.start !== false) startServer();

  return r?.status === 200;
}
