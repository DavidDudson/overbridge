import { gatesRegex } from "./ci-wait";
import { keyOf, readRerunCounts } from "./ci-wait-run";
import type { PrChecksTarget } from "./pr-checks";
import { contextFor } from "./pr-context-run";
import type { ContextReply } from "./pr-context-store";
import { failureOf, type PrStatus, type StatusFailure, statusOf, WatchState } from "./pr-status";
import { loadRepoConfig } from "./project-config";
import { metaDir } from "./paths";
import { readState } from "./state";
import { findWatchKey, isPaused } from "./watch";

/** `overbridge pr status [<repo>] [--pr n] [--fresh]`: one compact JSON line, from the bundle `pr context` holds. Read-only. */

export interface StatusDeps {
  context: (slug: string, pr: number, fresh: boolean) => Promise<ContextReply>;
  gates: (dir: string) => readonly string[];
  spent: (key: string) => number;
  watch: (slug: string, pr: number) => WatchState;
}

export const defaultStatusDeps = (): StatusDeps => ({
  context: (slug, pr, fresh) => contextFor(slug, pr, fresh),
  gates: (dir) => loadRepoConfig(dir).ci.gates,
  spent: (key) => readRerunCounts(metaDir())[key] ?? 0,
  watch: (slug, pr) => {
    const entry = readState().watching;
    const key = findWatchKey(entry, slug, pr);

    return key === undefined || entry?.[key] === undefined ? WatchState.None : isPaused(entry[key]) ? WatchState.Paused : WatchState.Watching;
  },
});

/** The repo name `overbridge` commands take, for the commands in `next`. */
const repoNameOf = (target: PrChecksTarget): string => target.dir.split("/").filter(Boolean).pop() ?? "";

export async function statusFor(target: PrChecksTarget, fresh: boolean, deps: StatusDeps = defaultStatusDeps()): Promise<({ ok: true } & PrStatus) | StatusFailure> {
  const repo = repoNameOf(target);
  const reply = await deps.context(target.slug, target.pr, fresh);

  if (!reply.ok) return failureOf("context", "no context for " + target.slug + "#" + target.pr + ": " + reply.reason, "overbridge pr status " + repo + " --pr " + target.pr + " --fresh");

  const b = reply.bundle;
  const note = reply.note === undefined ? undefined : (reply.stale === true ? "stale: " : "") + reply.note;

  const status = statusOf(b, {
    repo,
    gates: gatesRegex(deps.gates(target.dir)),
    spent: (name) => deps.spent(keyOf({ ...target, head: target.head ?? b.headSha }, name)),
    watch: deps.watch(target.slug, target.pr),
    localHead: target.head,
    ageMs: reply.ageMs,
    note,
  });

  return { ok: true, ...status };
}

/** Print the status (or the failure) as one JSON line. Always exit 0: a failure is data, as in `skill begin`. */
export async function prStatus(resolve: () => PrChecksTarget, fresh: boolean, repo: string | undefined, deps?: StatusDeps): Promise<number> {
  let out: object;

  try {
    out = await statusFor(resolve(), fresh, deps);
  } catch (e) {
    out = failureOf("target", e instanceof Error ? e.message : String(e), "overbridge pr status " + (repo ?? "<repo>") + " --pr <number>");
  }

  process.stdout.write(JSON.stringify(out) + "\n");

  return 0;
}
