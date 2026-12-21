import { isJsonObject, parseJson, stringField } from "./json";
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

