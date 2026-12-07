import { isOrchestrationTab } from "./orchestration";
import { blockOf, describeBlocker, isIceboxed, isPrBlocker, isRemoving, type Blocked, type PrBlocker, type State } from "./state";
import type { GhItem } from "./gh-bulk";

/** What the watch does with a workspace blocked on a PR. */
export const PrBlockVerdict = {
  /** Still open, with nothing new to report: keep waiting. */
  Wait: "wait",
  /** Merged: thaw the workspace to carry on. */
  Merged: "merged",
  /** Its CI failed or it conflicts on a head the block had not seen: thaw the workspace to decide what to do. */
  Changed: "changed",
  /** Closed without merging, or not found: surface it, thaw nothing. */
  Gone: "gone",
} as const;

export type PrBlockVerdict = (typeof PrBlockVerdict)[keyof typeof PrBlockVerdict];

export interface PrBlockDecision {
  verdict: PrBlockVerdict;
  why: string;
}

const FAILING_CHECKS: ReadonlySet<string> = new Set(["FAILURE", "ERROR"]);

/** The head of `item` with failed CI and the head with a conflict, as `Blocked.seen` records them. */
export function seenOf(item: GhItem): NonNullable<Blocked["seen"]> {
  const head = item.headSha ?? "";
  const seen: NonNullable<Blocked["seen"]> = {};

  if (item.checks !== undefined && FAILING_CHECKS.has(item.checks)) {
    seen.ci = head;
  }

  if (item.mergeable === "CONFLICTING") {
    seen.conflict = head;
  }

  return seen;
}

/** Decide one workspace blocked on a PR, from its read (`undefined`: the read failed, `null`: GitHub has no such PR). */
export function prBlockVerdict(blocked: Blocked & { on: PrBlocker }, item: GhItem | null | undefined): PrBlockDecision {
  const name = describeBlocker(blocked.on);

  if (item === undefined) {
    return { verdict: PrBlockVerdict.Wait, why: `${name} could not be read` };
  }

  if (item === null) {
    return { verdict: PrBlockVerdict.Gone, why: `${name} does not exist` };
  }

  if (item.state === "MERGED") {
    return { verdict: PrBlockVerdict.Merged, why: `${name} merged` };
  }

  if (item.state !== "OPEN") {
    return { verdict: PrBlockVerdict.Gone, why: `${name} was closed without merging` };
  }

  const now = seenOf(item);

  const changes = [
    now.ci !== undefined && now.ci !== blocked.seen?.ci ? "its CI failed" : undefined,
    now.conflict !== undefined && now.conflict !== blocked.seen?.conflict ? "it has a merge conflict" : undefined,
  ].filter((c) => c !== undefined);

  return changes.length ? { verdict: PrBlockVerdict.Changed, why: `${name}: ${changes.join(" and ")}` } : { verdict: PrBlockVerdict.Wait, why: `${name} is still open` };
}

/** `owner/name#n` or a GitHub PR URL as a PR blocker; undefined when it is neither. */
export function parsePrBlocker(ref: string): PrBlocker | undefined {
  const m = /^([\w.-]+\/[\w.-]+)#(\d+)$/.exec(ref) ?? /^https:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/pull\/(\d+)\/?$/.exec(ref);
  const pr = m ? Number(m[2]) : 0;

  return m && pr > 0 ? { slug: m[1]!, pr } : undefined;
}

/** Why `ws` cannot be blocked on a PR; undefined when it can. */
export function prBlockRefusal(state: State, ws: string): string | undefined {
  const w = state.workspaces[ws];

  if (!w) {
    return `no workspace '${ws}'`;
  }

  if (isOrchestrationTab(ws)) {
    return "an orchestration tab can neither be blocked nor block";
  }

  if (isIceboxed(w)) {
    return `${ws} is already ${blockOf(w) ? "blocked" : "iceboxed"}`;
  }

  return isRemoving(w) ? `${ws} is being removed` : undefined;
}

/** The handoff's next line for a workspace blocked on `b`. */
export const prBlockedNext = (b: PrBlocker): string =>
  `You are blocked on ${describeBlocker(b)}; overbridge's watch thaws you when it merges, or when its CI fails or it conflicts. If you were thawed by hand, check its state, then carry on`;

export const prMergedPrompt = (b: PrBlocker): string =>
  `The PR you were blocked on, ${describeBlocker(b)}, has merged. Merge the latest default branch into your branch, then carry on with the work you were waiting to do.`;

export const prChangedPrompt = (b: PrBlocker, why: string): string =>
  `You were blocked on ${describeBlocker(b)}, and ${why.slice(why.indexOf(": ") + 2)}. It is not yours to fix. Decide whether your work still waits on it: if it does, block on it again (the \`block\` tool with \`on-pr\` ${describeBlocker(b)}) and stop; if not, carry on.`;

/** Each workspace blocked on a PR, with its block. */
export const prBlocked = (state: State): { ws: string; blocked: Blocked & { on: PrBlocker } }[] =>
  Object.entries(state.workspaces).flatMap(([ws, w]) => {
    const blocked = blockOf(w);

    return blocked && isPrBlocker(blocked.on) && !blocked.gone && !isRemoving(w) ? [{ ws, blocked: { ...blocked, on: blocked.on } }] : [];
  });

export interface PrBlockDeps {
  state: () => State;
  /** Read `numbers` of `slug` in one call: null for a number GitHub has none of; undefined when the read failed. */
  read: (slug: string, numbers: number[]) => Promise<Record<number, GhItem | null> | undefined>;
  thaw: (ws: string, prompt: string) => void;
  /** Record that the blocker went without merging. */
  gone: (ws: string, why: string) => void;
  log: (line: string) => void;
}

/** Thaw each workspace whose PR blocker merged or changed, and surface each whose blocker closed. One read per repo; one workspace's failure never stops the rest. */
export async function resolvePrBlockers(deps: PrBlockDeps): Promise<Record<string, PrBlockVerdict>> {
  const blocked = prBlocked(deps.state());
  const slugs = [...new Set(blocked.map((b) => b.blocked.on.slug.toLowerCase()))];

  const reads = new Map(
    await Promise.all(
      slugs.map(async (slug) => {
        const numbers = [...new Set(blocked.filter((b) => b.blocked.on.slug.toLowerCase() === slug).map((b) => b.blocked.on.pr))];

        try {
          return [slug, await deps.read(slug, numbers)] as const;
        } catch {
          return [slug, undefined] as const;
        }
      }),
    ),
  );

  return Object.fromEntries(
    blocked.map(({ ws, blocked: b }) => {
      const items = reads.get(b.on.slug.toLowerCase());
      const { verdict, why } = prBlockVerdict(b, items === undefined ? undefined : (items[b.on.pr] ?? null));

      try {
        if (verdict === PrBlockVerdict.Merged) {
          deps.thaw(ws, prMergedPrompt(b.on));
          deps.log(`thawed ${ws}: ${why}`);
        } else if (verdict === PrBlockVerdict.Changed) {
          deps.thaw(ws, prChangedPrompt(b.on, why));
          deps.log(`thawed ${ws}: ${why}`);
        } else if (verdict === PrBlockVerdict.Gone) {
          deps.gone(ws, why);
          deps.log(`${ws} stays frozen: ${why}; \`overbridge thaw ${ws}\` or block it on something else`);
        }
      } catch (e) {
        deps.log(`${ws}: PR block check failed: ${e instanceof Error ? e.message : String(e)}`);
      }

      return [ws, verdict] as const;
    }),
  );
}
