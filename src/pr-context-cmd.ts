import type { PrChecksTarget } from "./pr-checks";
import { renderContext, type RenderOptions, viewOf } from "./pr-context";
import { contextFor } from "./pr-context-run";

/** `overbridge pr context [<repo>] [--pr n] [--fresh] [--full] [--json]`: the PR's context bundle, read-only. */

export interface ContextFlags {
  /** Read GitHub again instead of serving the held bundle. */
  fresh: boolean;
  full: boolean;
  json: boolean;
}

/** Print the bundle (text, or JSON with `--json`) with its age; exit 1 with the reason when there is none. */
export async function prContext(target: PrChecksTarget, flags: ContextFlags): Promise<number> {
  const reply = await contextFor(target.slug, target.pr, flags.fresh);

  if (!reply.ok) {
    console.error("no context for " + target.slug + "#" + target.pr + ": " + reply.reason);

    return 1;
  }

  const options: RenderOptions = { full: flags.full, ageMs: reply.ageMs };

  if (reply.note !== undefined) options.note = "stale: " + reply.note;

  process.stdout.write(flags.json ? JSON.stringify(viewOf(reply.bundle, options)) + "\n" : renderContext(reply.bundle, options));

  return 0;
}

/** After `pr reply|resolve`: read the PR's bundle again so the next `pr context` shows the thread as it is. Best effort, one line. */
export async function refreshAfterThread(slug: string, pr: number): Promise<string> {
  try {
    const reply = await contextFor(slug, pr, true);

    return reply.ok && reply.stale !== true ? "context of " + slug + "#" + pr + " refreshed" : "context of " + slug + "#" + pr + " not refreshed: " + (reply.ok ? (reply.note ?? "stale") : reply.reason);
  } catch (e) {
    return "context of " + slug + "#" + pr + " not refreshed: " + (e instanceof Error ? e.message : String(e));
  }
}
