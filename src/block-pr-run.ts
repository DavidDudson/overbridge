import { markBlockerGone } from "./block";
import { type PrBlockDeps, type PrReads, resolvePrBlockers } from "./block-pr";
import { GhBulk, Need } from "./gh-bulk";
import { type GhReply, type GhRequest, runGhRequest } from "./gh-bulk-api";
import { thaw } from "./icebox";
import { call, startServer } from "./server-net";
import { readState } from "./state";
import { log } from "./util";

/** One `items` read: the server's store and rate-limit pause when it answers, else this process with a throwaway store. */
async function ask(req: GhRequest): Promise<GhReply> {
  const r = await call("POST", "/gh/read", { timeoutMs: 60_000, body: JSON.stringify(req) });

  if (!r) {
    startServer();
  } else if (r.status === 200) {
    try {
      // SAFETY: the server sends a GhReply
      return JSON.parse(r.body) as GhReply;
    } catch {
      // an unreadable reply falls through to a direct read
    }
  }

  return runGhRequest(new GhBulk({ run: (await import("./pr-batch")).ghRun }), req);
}

/** `numbers` of `slug` with their state and checks; undefined when the read failed. */
async function readPrs(slug: string, numbers: number[]): Promise<PrReads | undefined> {
  const reply = await ask({ op: "items", repo: slug, numbers, need: Need.State });

  if (reply.error !== undefined || !reply.items) {
    return undefined;
  }

  return Object.fromEntries(Object.entries(reply.items).map(([n, read]) => [Number(n), read.item] as const));
}

const defaultPrBlockDeps = (): PrBlockDeps => ({
  state: readState,
  read: readPrs,
  thaw: (ws, prompt) => thaw(ws, { prompt }),
  gone: markBlockerGone,
  log,
});

/** Run by the watch tick: thaw or surface each workspace blocked on a PR. A failure is logged, never thrown. */
export async function runPrBlockers(deps: PrBlockDeps = defaultPrBlockDeps()): Promise<void> {
  try {
    await resolvePrBlockers(deps);
  } catch (e) {
    deps.log(`block: PR blockers failed: ${e instanceof Error ? e.message : String(e)}`);
  }
}
