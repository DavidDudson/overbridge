import { readState } from "./state";
import { isRemoving, type WorkspaceState } from "./state";
import { loadRepos } from "./config";
import { loadRootLayers } from "./project-config";
import { metaDir } from "./paths";
import { defaultMux } from "./mux";
import { findPane } from "./panes";
import { readAgentAt, readAgentDetail } from "./agent-state";
import { readTurn } from "./gauge";
import { claimedCache, gitClean } from "./top";
import { displayStacks, localStacks } from "./stack";
import { openProposals } from "./change-proposal-store";
import { pendingCount } from "./check-wake";
import { readWake } from "./check-wake-store";
import { reportError } from "./engine-error";
import { holderOf, runReviewTick, sendWatchTask, slugOf } from "./watch-run";
import { holdings } from "./commands";
import { beginRemoval, Landing } from "./remove";
import { CleanupCause } from "./cleanup-log";
import { typeInto } from "./send";
import { thaw } from "./icebox";
import { runLocalReviewTick } from "./local-review-tick";
import { serverRefreshPrList } from "./server-client";
import { refreshPrList } from "./prlist-refresh";
import type { WatchEntry } from "./state";

/**
 * What the Rust tick (`crates/obd/src/watch_run.rs`) cannot read yet: one JSON document per tick, so the daemon spends one
 * process on it, not one per question. Everything here is a read; `clean` and `holder` are asked per workspace through
 * `watchEffect`.
 */
export function watchFacts() {
  const state = readState();
  const mux = defaultMux();
  const inSession = mux.inSession();
  const tabs = inSession ? mux.tabs() : [];
  const panes = inSession ? mux.listPanes() : [];
  const layers = loadRootLayers();
  const wakesOn = layers.checkWake.enabled;

  const workspaces = Object.fromEntries(
    Object.entries(state.workspaces).map(([ws, w]: [string, WorkspaceState]) => {
      const cache = claimedCache(ws);

      return [
        ws,
        {
          agent: { state: readAgentDetail(ws)?.state, atMs: readAgentAt(ws), turnStartMs: readTurn(ws)?.startedAt },
          cache: { prsOpen: cache.prsOpen, merged: cache.merged, title: cache.title },
          hasAgentPane: !inSession || (tabs.includes(ws) && findPane(panes, ws, "claude") !== undefined),
          waitsOnChecks: wakesOn && pendingCount(readWake(ws)) > 0,
          proposals: openProposals(metaDir(), ws),
          removing: isRemoving(w),
        },
      ];
    }),
  );

  const repos: Record<string, string | null> = {};
  const stacks: Record<string, { display: string[][]; local: { branch: string; pr?: number }[][] }> = {};

  for (const repo of Object.keys(loadRepos())) {
    repos[repo] = slugOf(repo) ?? null;
  }

  const claimed = new Set(Object.values(state.workspaces).flatMap((w) => Object.keys(w.repos)));

  for (const repo of claimed) {
    try {
      stacks[repo] = { display: displayStacks(repo).map((s) => s.layers.map((l) => l.branch)), local: localStacks(repo).map((s) => s.layers.map((l) => ({ branch: l.branch, pr: l.pr }))) };
    } catch {
      // a repo whose stacks cannot be read has none, as in `stackBranches`
    }
  }

  return {
    watch: { ...layers.watch, bots: layers.watch.bots.map((r) => ({ regex: r.source, flags: r.flags })) },
    githubOrgs: layers.githubOrgs,
    reviewsOn: layers.reviewEnv.enabled,
    wakesOn,
    inSession,
    focused: inSession ? mux.currentTab() : undefined,
    workspaces,
    repos,
    stacks,
  };
}

/** What the Rust tick sends an effect on stdin: only the fields that effect reads are present. */
export interface WatchEffectInput {
  ws?: string;
  repo?: string;
  branch?: string;
  pr?: number;
  prompt?: string;
  entry?: WatchEntry;
}

/** What an effect answers: each effect's own result, or `null` where it found nothing. */
export type WatchEffectValue =
  | Awaited<ReturnType<typeof watchFacts>>
  | Awaited<ReturnType<typeof gitClean>>
  | Awaited<ReturnType<typeof sendWatchTask>>
  | Awaited<ReturnType<typeof preTick>>
  | Awaited<ReturnType<typeof postTick>>
  | NonNullable<ReturnType<typeof holderOf>>
  | NonNullable<ReturnType<typeof beginRemoval>>
  | boolean
  | null;

/** One effect or on-demand read for the Rust tick: `input` is parsed from stdin, the answer is printed as JSON. A throw is the caller's `{error}`. */
export async function watchEffect(kind: string, input: WatchEffectInput): Promise<WatchEffectValue> {
  switch (kind) {
    case "facts":
      return watchFacts();
    case "clean":
      return gitClean(String(input.ws));
    case "holder": {
      const repo = String(input.repo);
      const stacks = localStacks(repo);

      return holderOf(readState(), repo, String(input.branch), Number(input.pr), stacks, holdings(repo, stacks)) ?? null;
    }

    case "deliver":
      // SAFETY: the Rust tick sends the WatchEntry it read from state.json
      return sendWatchTask(input.entry as WatchEntry, String(input.prompt));
    case "nudge":
      typeInto(String(input.ws), String(input.prompt));

      return true;
    case "remove":
      return beginRemoval(String(input.ws), { landing: Landing.IfFocused, cause: CleanupCause.Watching }) ?? null;
    case "thaw":
      thaw(String(input.ws));

      return true;
    case "pre":
      return preTick();
    case "post":
      return postTick();
    default:
      throw new Error(`unknown watch effect ${kind}`);
  }
}

/** What `runWatchTick` does before the PR tick: refresh the @prs list, run the local review tick and the check wake. Says which workspaces the wake just typed into. */
async function preTick(): Promise<{ woken: string[] }> {
  const layers = loadRootLayers();
  const woken = new Set<string>();

  try {
    await runLocalReviewTick();
  } catch (e) {
    reportError("watch", e, { what: "local review tick" });
  }

  if (layers.checkWake.enabled) {
    try {
      const wake = await (await import("./check-wake-run")).runWakeTick();
      [...wake.delivered, ...wake.thawed].forEach((ws) => woken.add(ws));
    } catch (e) {
      reportError("watch", e, { what: "check wake tick" });
    }
  }

  if (layers.watch.enabled) {
    try {
      if (!(await serverRefreshPrList("prs"))) await refreshPrList("prs");
    } catch (e) {
      reportError("watch", e, { what: "@prs refresh" });
    }
  }

  return { woken: [...woken] };
}

/** What `runWatchTick` does after the PR tick: the PR blockers and the review environments. */
async function postTick(): Promise<true> {
  const layers = loadRootLayers();

  if (layers.watch.enabled) await (await import("./block-pr-run")).runPrBlockers();

  if (layers.reviewEnv.enabled) await runReviewTick();

  return true;
}
