import { flatLine } from "./send";

/**
 * `overbridge fleet` and `overbridge fleet send`: the orchestrator's two loops in one call each. `fleetRows` folds every workspace's claims,
 * heads, dirty flag, gh-stack position and agent state into one list with counts, where the loop was `status --all` plus a read per workspace.
 * `sendMany` types one message into several agent panes and reports each, where the loop was one `send` per workspace. Pure over injected deps.
 */

export interface FleetRepo {
  repo: string;
  branch: string;
  pr?: number | undefined;
  head: string;
  dirty: boolean;
  /** gh-stack position, `2/4`, when stacked. */
  stack?: string | undefined;
}

export interface FleetInput {
  ws: string;
  agent: string;
  /** The agent's state (`busy`, `idle`, `waiting`...); unread when the hook never wrote one. */
  state?: string | undefined;
  iceboxed: boolean;
  repos: FleetRepo[];
}

export interface FleetRow extends FleetInput {
  /** `iceboxed`, else the agent state, else `unknown`. */
  status: string;
  dirty: boolean;
}

export interface Fleet {
  workspaces: FleetRow[];
  /** Workspaces per status. */
  counts: Record<string, number>;
}

/** One row per workspace, iceboxed ones included and marked, with counts per status. `only` keeps the named statuses. */
export function fleetRows(inputs: readonly FleetInput[], only: readonly string[] = []): Fleet {
  const rows = inputs.map((i): FleetRow => ({ ...i, status: i.iceboxed ? "iceboxed" : (i.state ?? "unknown"), dirty: i.repos.some((r) => r.dirty) }));
  const workspaces = only.length === 0 ? rows : rows.filter((r) => only.includes(r.status));
  const counts: Record<string, number> = {};

  for (const r of workspaces) counts[r.status] = (counts[r.status] ?? 0) + 1;

  return { workspaces, counts };
}

export interface SendOutcome {
  ws: string;
  ok: boolean;
  /** Why it was not sent. */
  error?: string;
}

export interface SendManyResult {
  ok: boolean;
  sent: number;
  results: SendOutcome[];
}

/** Workspace names from a comma or space separated list, in order, each once. */
export const namesOf = (list: string): string[] => [...new Set(list.split(/[\s,]+/).filter(Boolean))];

/**
 * `send` to every name in turn. One that cannot be sent (unknown, a Claude workspace, no pane) is reported and the rest still go:
 * `send` throws its reason, which becomes that row's `error`.
 */
export function sendMany(names: readonly string[], text: string, send: (ws: string, text: string) => void): SendManyResult {
  const unique = [...new Set(names)];

  if (unique.length === 0) return { ok: false, sent: 0, results: [{ ws: "", ok: false, error: "no workspace named" }] };

  if (!flatLine(text)) return { ok: false, sent: 0, results: unique.map((ws) => ({ ws, ok: false, error: "the message is empty" })) };

  const results = unique.map((ws): SendOutcome => {
    try {
      send(ws, text);

      return { ws, ok: true };
    } catch (e) {
      return { ws, ok: false, error: e instanceof Error ? e.message : String(e) };
    }
  });

  return { ok: results.every((r) => r.ok), sent: results.filter((r) => r.ok).length, results };
}
