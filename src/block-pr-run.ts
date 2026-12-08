import { markBlockerGone } from "./block";
import { loadRootLayers } from "./project-config";
import { parsePrBlocker, prBlockedNext, prBlockRefusal, type PrBlockDeps, type PrReads, resolvePrBlockers, seenOf } from "./block-pr";
import { GhBulk, Need } from "./gh-bulk";
import { type GhReply, type GhRequest, runGhRequest } from "./gh-bulk-api";
import { icebox, type IceboxOptions, thaw } from "./icebox";
import { call, startServer } from "./server-net";
import { IceboxReason, readState } from "./state";
import { fail, log } from "./util";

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
export async function readPrs(slug: string, numbers: number[]): Promise<PrReads | undefined> {
  const reply = await ask({ op: "items", repo: slug, numbers, need: Need.State });

  if (reply.error !== undefined || !reply.items) {
    return undefined;
  }

  return Object.fromEntries(Object.entries(reply.items).map(([n, read]) => [Number(n), read.item] as const));
}

export interface BlockOnPrDeps {
  read: typeof readPrs;
  /** The watch reads PR blockers; with it off nothing would ever thaw the workspace. */
  watchEnabled: () => boolean;
  freeze: (ws: string, opts: IceboxOptions) => Promise<string>;
}

export const defaultBlockOnPrDeps = (): BlockOnPrDeps => ({ read: readPrs, watchEnabled: () => loadRootLayers().watch.enabled, freeze: (ws, opts) => icebox(ws, opts) });

/**
 * `overbridge block <ws> --on-pr <ref>`: freeze `ws` like icebox until the PR merges, its CI fails or it conflicts. Failed CI or
 * a conflict already on the PR's head is recorded as seen, so only a change wakes it. Returns the handoff path.
 */
export async function blockOnPr(ws: string, ref: string, deps: BlockOnPrDeps = defaultBlockOnPrDeps()): Promise<string> {
  const on = parsePrBlocker(ref);

  if (!on) {
    fail(`not a PR: '${ref}'; pass owner/name#number or a GitHub PR URL`);
  }

  if (!deps.watchEnabled()) {
    fail("the watch is off (`watch.enabled` in the root config.yml), so nothing would read the PR or thaw the workspace; turn it on, or wait on the PR by hand");
  }

  const refusal = prBlockRefusal(readState(), ws);

  if (refusal) {
    fail(refusal);
  }

  const item = (await deps.read(on.slug, [on.pr]))?.[on.pr];

  if (!item) {
    fail(`${on.slug}#${on.pr} ${item === null ? "does not exist" : "could not be read from GitHub"}; check the reference and try again`);
  }

  if (item.state !== "OPEN") {
    fail(`${on.slug}#${on.pr} is ${item.state.toLowerCase()}, so there is nothing to wait for`);
  }

  return deps.freeze(ws, { reason: IceboxReason.Blocked, blocked: { onPr: on, seen: seenOf(item) }, next: prBlockedNext(on) });
}

export const defaultPrBlockDeps = (): PrBlockDeps => ({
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
