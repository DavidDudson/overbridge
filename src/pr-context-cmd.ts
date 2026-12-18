import { contextFor } from "./pr-context-run";

/** After `pr reply|resolve`: read the PR's bundle again so the next `pr context` shows the thread as it is. Best effort, one line. */
export async function refreshAfterThread(slug: string, pr: number): Promise<string> {
  try {
    const reply = await contextFor(slug, pr, true);

    return reply.ok && reply.stale !== true ? "context of " + slug + "#" + pr + " refreshed" : "context of " + slug + "#" + pr + " not refreshed: " + (reply.ok ? (reply.note ?? "stale") : reply.reason);
  } catch (e) {
    return "context of " + slug + "#" + pr + " not refreshed: " + (e instanceof Error ? e.message : String(e));
  }
}
