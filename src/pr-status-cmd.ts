import { gatesRegex } from "./ci-checks";
import { keyOf, readRerunCounts } from "./ci-rerun-run";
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
  rerunsSpent: (key: string) => number;
  watch: (slug: string, pr: number) => WatchState;
}

export const defaultStatusDeps = (): StatusDeps => ({
  context: (slug, pr, fresh) => contextFor(slug, pr, fresh),
  gates: (dir) => loadRepoConfig(dir).ci.gates,
  rerunsSpent: (key) => readRerunCounts(metaDir())[key] ?? 0,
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
  const notes = reply.note === undefined ? [] : [(reply.stale === true ? "stale: " : "") + reply.note];

  // gates and the watch are extra facts: a config or state file that cannot be read must not hide a status that was read
  const optional = <T>(what: string, read: () => T, fallback: T): T => {
    try {
      return read();
    } catch (e) {
      notes.push(what + " not read: " + (e instanceof Error ? e.message : String(e)));

      return fallback;
    }
  };

  const gates = optional("ci.gates", () => gatesRegex(deps.gates(target.dir)), undefined);
  const watch = optional("watch state", () => deps.watch(target.slug, target.pr), WatchState.None);

  const status = statusOf(b, {
    repo,
    gates,
    rerunsSpent: (name) => deps.rerunsSpent(keyOf(target, name)),
    watch,
    localHead: target.head,
    fresh,
    ageMs: reply.ageMs,
    note: notes.length === 0 ? undefined : notes.join("; "),
  });

  return { ok: true, ...status };
}

/** Print the status (or the failure) as one JSON line. Always exit 0: a failure is data, as in `skill begin`. */
export async function prStatus(resolve: () => PrChecksTarget, fresh: boolean, repo: string | undefined, deps?: StatusDeps, out: (line: string) => void = (line) => void process.stdout.write(line)): Promise<number> {
  let result: object;

  try {
    result = await statusFor(resolve(), fresh, deps);
  } catch (e) {
    result = failureOf("target", e instanceof Error ? e.message : String(e), "overbridge pr status " + (repo ?? "<repo>") + " --pr <number>");
  }

  out(JSON.stringify(result) + "\n");

  return 0;
}
