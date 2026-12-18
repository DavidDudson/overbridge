import { cover, type Stack } from "./stack";
import { isIceboxed, isRemoving, type State } from "./state";
import type { TriageClaim } from "./pr-triage";

export interface ClaimReaders {
  slugOf: (repo: string) => string | undefined;
  /** A repo's stacks; throws when its catalog cannot be read. */
  stacksOf: (repo: string) => Stack[];
  /** Whether `ws`'s agent is at rest; unread means not idle. */
  idle?: (ws: string) => boolean;
}

/** Every claim's PRs, widened to the whole stack it sits in. A stack catalog that cannot be read counts only the claimed PR. */
export function claimsOf(state: Pick<State, "workspaces" | "watching">, readers: ClaimReaders): TriageClaim[] {
  const stacksOr = (repo: string): Stack[] => {
    try {
      return readers.stacksOf(repo);
    } catch {
      return [];
    }
  };

  return Object.entries(state.workspaces).flatMap(([ws, w]) => {
    if (isRemoving(w)) {
      return [];
    }

    return Object.entries(w.repos).flatMap(([repo, c]) => {
      const slug = readers.slugOf(repo);

      if (!slug || (!c.branch && c.pr === undefined)) {
        return [];
      }

      const held = Object.values(state.watching ?? {}).some((e) => e.ws === ws && e.slug.toLowerCase() === slug.toLowerCase());

      return [{ ws, slug, prs: cover(stacksOr(repo), [c.branch], [c.pr]).prs, iceboxed: isIceboxed(w), idle: readers.idle?.(ws) ?? false, watched: held }];
    });
  });
}
