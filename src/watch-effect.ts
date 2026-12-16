import { loadRootLayers } from "./project-config";
import { reportError } from "./engine-error";
import { runReviewTick, sendWatchTask } from "./watch-run";
import { beginRemoval, Landing } from "./remove";
import { CleanupCause } from "./cleanup-log";
import { typeInto } from "./send";
import { thaw } from "./icebox";
import { runLocalReviewTick } from "./local-review-tick";
import { serverRefreshPrList } from "./server-client";
import { refreshPrList } from "./prlist-refresh";
import type { WatchEntry } from "./state";

/** What the Rust tick sends an effect on stdin: only the fields that effect reads are present. */
export interface WatchEffectInput {
  ws?: string;
  prompt?: string;
  entry?: WatchEntry;
}

/** What an effect answers: each effect's own result, or `null` where it found nothing. */
export type WatchEffectValue =
  | Awaited<ReturnType<typeof sendWatchTask>>
  | Awaited<ReturnType<typeof preTick>>
  | Awaited<ReturnType<typeof postTick>>
  | NonNullable<ReturnType<typeof beginRemoval>>
  | boolean
  | null;

/** One effect or on-demand read for the Rust tick: `input` is parsed from stdin, the answer is printed as JSON. A throw is the caller's `{error}`. */
export async function watchEffect(kind: string, input: WatchEffectInput): Promise<WatchEffectValue> {
  switch (kind) {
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
