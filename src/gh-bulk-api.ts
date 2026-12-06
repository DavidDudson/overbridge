import { buildHeadsQuery, buildSearchQuery, type GhBulk, type GhItem, parseHeads, parseSearch, type ReadOptions, type ItemRead, type Need } from "./gh-bulk";

/**
 * What `overbridge gh` asks the server (`POST /gh/read`) and what comes back. `runGhRequest` runs one against a `GhBulk`,
 * the server's shared one or, with no server, a throwaway one in the CLI, so both paths answer the same.
 */

export type GhRequest =
  | { op: "items"; repo: string; numbers: number[]; need: Need; fresh?: boolean; body?: boolean; links?: boolean; heads?: Record<number, string> }
  | { op: "heads"; repo: string; heads: string[]; state: string; limit: number; fresh?: boolean }
  | { op: "search"; query: string; limit: number; fresh?: boolean };

export interface GhReply {
  items?: Record<number, ItemRead>;
  /** A list read: the items in order (`heads` groups them by branch). */
  list?: GhItem[];
  byHead?: Record<string, GhItem[]>;
  total?: number;
  ageMs?: number;
  error?: string;
}

export const MAX_NUMBERS = 200;
export const MAX_LIST = 100;

/** The GitHub states a `--state` flag names, as `pullRequests(states:)` takes them. */
const PR_STATES = new Map<string, string[]>([["open", ["OPEN"]], ["closed", ["CLOSED"]], ["merged", ["MERGED"]], ["all", []]]);

/** Reject a request the server should not run: too many items, a bad repo, an unknown state. */
export function requestProblem(r: GhRequest): string | undefined {
  const slug = /^[\w.-]+\/[\w.-]+$/;

  if (r.op === "items") {
    if (!slug.test(r.repo)) return "repo must be owner/name";

    if (r.numbers.length === 0 || r.numbers.length > MAX_NUMBERS || !r.numbers.every((n) => Number.isInteger(n) && n > 0)) return "numbers must be 1 to " + MAX_NUMBERS + " positive integers";

    return undefined;
  }

  if (r.op === "heads") {
    if (!slug.test(r.repo)) return "repo must be owner/name";

    if (r.heads.length === 0 || r.heads.length > 50) return "heads must be 1 to 50 branch names";

    return PR_STATES.has(r.state) ? undefined : "state must be open, closed, merged or all";
  }

  return r.query.trim() === "" || r.query.length > 1000 ? "query must be 1 to 1000 characters" : undefined;
}

export async function runGhRequest(bulk: GhBulk, r: GhRequest): Promise<GhReply> {
  const problem = requestProblem(r);

  if (problem) throw new Error(problem);

  if (r.op === "items") {
    const ro: ReadOptions = { need: r.need };

    if (r.fresh) ro.fresh = true;

    if (r.body) ro.body = true;

    if (r.links) ro.links = true;

    if (r.heads) ro.heads = r.heads;
    const got = await bulk.read(r.repo, r.numbers, ro);

    return got.error ? { items: got.items, error: got.error } : { items: got.items };
  }

  const limit = Math.min(Math.max(1, r.limit), MAX_LIST);

  if (r.op === "heads") {
    const [owner, name] = r.repo.split("/");
    const states = PR_STATES.get(r.state) ?? [];
    const key = "heads:" + r.repo + ":" + r.state + ":" + limit + ":" + r.heads.join(",");

    const got = await bulk.list(key, r.fresh === true, async () => {
      const p = await bulk.graphql(["-f", "query=" + buildHeadsQuery(r.heads, states, Math.min(limit, 20)), "-f", "owner=" + owner, "-f", "name=" + name], (out) => parseHeads(out, r.repo, r.heads));

      return { value: p.value, items: Object.values(p.value).flat() };
    });

    const reply: GhReply = { byHead: got.value, list: Object.values(got.value).flat(), ageMs: got.ageMs };

    return got.error ? { ...reply, error: got.error } : reply;
  }

  const key = "search:" + limit + ":" + r.query;

  const got = await bulk.list(key, r.fresh === true, async () => {
    const p = await bulk.graphql(["-f", "query=" + buildSearchQuery(limit), "-f", "q=" + r.query], (out) => parseSearch(out, ""));

    return { value: p.value, items: p.value.items };
  });

  const reply: GhReply = { list: got.value.items, total: got.value.total, ageMs: got.ageMs };

  return got.error ? { ...reply, error: got.error } : reply;
}
