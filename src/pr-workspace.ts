import { type AgentState, glyphFor } from "./agent-state";
import type { PrRow } from "./pr-rows";
import type { TriageClaim } from "./pr-triage";
import type { WatchEntry } from "./state";
import { findWatchKey } from "./watch";

/** The overbridge workspace behind one PR on the @prs list, as its row shows it. */
export interface WsCell {
  ws: string;
  /** The hotkey number the sidebar shows; none for an iceboxed workspace or one the watch removed. */
  digit?: number;
  state?: AgentState;
  iceboxed: boolean;
  /** The watch removed the workspace and recreates it when a trigger fires. */
  asleep: boolean;
  /** The agent's current turn was started by the watch (its prompt carried the watch marker), not by the user. */
  watchTurn?: boolean;
}

export interface WsFacts {
  claims: readonly TriageClaim[];
  watching: Readonly<Record<string, WatchEntry>> | undefined;
  /** Workspace name to hotkey number. */
  numbers: ReadonlyMap<string, number>;
  /** Whether the workspace exists in state. */
  exists: (ws: string) => boolean;
  stateOf: (ws: string) => AgentState | undefined;
  /** Whether the workspace's current turn is a watch turn. */
  inWatchTurn: (ws: string) => boolean;
  /** The agent the workspace runs; Claude when unset. agy's hook has no prompt, so it never sets the watch-turn marker. */
  agentOf?: (ws: string) => string | undefined;
}

const sameSlug = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/**
 * Whether the agent's current turn is the watch's. Claude's hook marks it exactly. agy's cannot, so its turn counts as the
 * trigger's until the watch enrolls it again, which moves `turnStartedAt` past `firedAt`.
 */
function inTriggerTurn(f: WsFacts, ws: string, entry: Pick<WatchEntry, "firedAt" | "turnStartedAt"> | undefined): boolean {
  if (f.agentOf?.(ws) !== "agy") return f.inWatchTurn(ws);

  return entry?.firedAt !== undefined && (entry.turnStartedAt === undefined || entry.turnStartedAt < entry.firedAt);
}

function cellOf(f: WsFacts, ws: string, iceboxed: boolean, entry?: WatchEntry): WsCell {
  const cell: WsCell = { ws, state: f.stateOf(ws), iceboxed, asleep: false };
  const digit = f.numbers.get(ws);

  if (digit !== undefined) cell.digit = digit;

  if (inTriggerTurn(f, ws, entry)) cell.watchTurn = true;

  return cell;
}

/** The workspace each row's PR belongs to, by URL: the one claiming it, else the one a watch entry names (asleep when removed). */
export function wsCells(rows: readonly Pick<PrRow, "repo" | "number" | "url">[], f: WsFacts): Map<string, WsCell> {
  const out = new Map<string, WsCell>();

  for (const r of rows) {
    const claim = f.claims.find((c) => sameSlug(c.slug, r.repo) && c.prs.has(r.number));

    const key = findWatchKey(f.watching, r.repo, r.number);
    const entry = key ? f.watching?.[key] : undefined;

    if (claim) {
      out.set(r.url, cellOf(f, claim.ws, claim.iceboxed, entry?.ws === claim.ws ? entry : undefined));
      continue;
    }

    if (entry) {
      out.set(r.url, f.exists(entry.ws) ? cellOf(f, entry.ws, false, entry) : { ws: entry.ws, iceboxed: false, asleep: true });
    }
  }

  return out;
}

/** The workspace column: hotkey number, state glyph and state; empty when no workspace holds the PR. */
export function wsText(c: WsCell | undefined): string {
  if (!c) return "";

  if (c.asleep) return "asleep";

  if (c.iceboxed) return "iced";

  return `${c.digit ?? "?"} ${glyphFor(c.state)} ${c.state ?? "?"}`;
}

/** What a watch trigger's reason asks the workspace to do, in the words the summary uses. */
export function doingOf(firedFor: string | undefined): string {
  const why = (firedFor ?? "").toLowerCase();

  if (why.includes("conflict")) return "resolving conflicts";

  if (why.includes("ci")) return "fixing CI";

  return "handling feedback";
}

const WORKING: readonly AgentState[] = ["busy", "bg", "waiting"];

/** How many watched workspaces are at work on a trigger, by what they do: `2 resolving conflicts, 1 fixing CI`. Empty when none. */
export function watchActivity(items: Iterable<{ entry: Pick<WatchEntry, "firedFor" | "firedAt" | "paused">; cell: WsCell | undefined }>): string {
  const counts = new Map<string, number>();

  for (const { entry, cell } of items) {
    if (cell?.watchTurn && !entry.paused && cell.state && WORKING.includes(cell.state)) counts.set(doingOf(entry.firedFor), (counts.get(doingOf(entry.firedFor)) ?? 0) + 1);
  }

  return [...counts].map(([what, n]) => `${n} ${what}`).join(", ");
}
