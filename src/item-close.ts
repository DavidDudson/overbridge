import type { NewItem, Provider, WorkItem } from "./pm/provider";
import { ItemStatus } from "./pm/provider";

export const CloseMode = { Done: "done", Partial: "partial" } as const;

export type CloseMode = (typeof CloseMode)[keyof typeof CloseMode];

/** The line a gap item carries so a rerun finds it instead of filing it again. */
export const gapMarker = (id: string): string => `overbridge-gap-of: ${id}`;

export interface CloseRequest {
  id: string;
  mode: CloseMode;
  /** What was left undone; filed as an item under the same parent. */
  gap?: string;
  /** How the gap reached the command, to print the exact command to run again. */
  gapFrom?: "arg" | "stdin";
}

/** The result of an item close, printed as compact JSON with ok first. */
export type CloseResult =
  | { ok: true; id: string; url: string; closed: boolean; commented: boolean; gap?: { id: string; url: string; existed: boolean } }
  | { ok: false; step: CloseStep; done: CloseStep[]; error: string; next: string };

export type CloseStep = "gap" | "comment" | "close";

const shellQuote = (s: string): string => `'${s.replace(/'/g, "'\\''")}'`;

/** The command that reruns the request: every step is idempotent, so it is the same command. */
export function rerunCommand(request: CloseRequest): string {
  const gap = request.gap === undefined ? "" : request.gapFrom === "stdin" ? " --gap-file -" : ` --gap ${shellQuote(request.gap)}`;

  return `overbridge item close ${request.id} --${request.mode}${gap}`;
}

/** A gap item's title: the first line of the gap, cut at 80 characters. */
export function gapTitle(gap: string): string {
  const first = (gap.split(/\r?\n/).find((line) => line.trim()) ?? "").replace(/^#+\s*/, "").trim();

  return first.length > 80 ? `${first.slice(0, 77).trimEnd()}...` : first;
}

/**
 * Close or comment on an item and file its gap. Steps run in order (gap, then the comment or the close) and each skips
 * itself when its effect is already there: a gap item carrying the marker, a finished item, an identical comment. A failure
 * returns the step, the steps already done and the command to run again.
 */
export function closeItem(provider: Provider, request: CloseRequest): CloseResult {
  const { id, mode } = request;
  const done: CloseStep[] = [];
  const stop = (step: CloseStep, error: string): CloseResult => ({ ok: false, step, done, error, next: rerunCommand(request) });
  const url = provider.link(id);
  const gapText = request.gap?.trim();
  let gap: { item: WorkItem; existed: boolean } | undefined;

  if (gapText) {
    try {
      const marker = gapMarker(id);
      const found = provider.findByBody(marker);

      if (found) {
        gap = { item: found, existed: true };
      } else {
        const parent = provider.parentOf(id);
        const body = `${gapText}\n\nFollow-up to ${url}.\n\n${marker}`;

        const filed: NewItem = { title: gapTitle(gapText), body };

        if (parent) filed.parent = parent;
        gap = { item: provider.createItem(filed), existed: false };
      }

      done.push("gap");
    } catch (e) {
      return stop("gap", e instanceof Error ? e.message : String(e));
    }
  }

  let commented = false;
  let closed = false;

  if (mode === CloseMode.Partial) {
    try {
      commented = provider.commentItem(id, gap ? `Partly done. The rest: ${gap.item.url}` : "Partly done.");
      done.push("comment");
    } catch (e) {
      return stop("comment", e instanceof Error ? e.message : String(e));
    }
  } else {
    try {
      if (provider.status(id) !== ItemStatus.Done) {
        provider.closeItem(id);
        closed = true;
      }

      done.push("close");
    } catch (e) {
      return stop("close", e instanceof Error ? e.message : String(e));
    }
  }

  const result: CloseResult = { ok: true, id, url, closed, commented };

  if (gap) result.gap = { id: gap.item.id, url: gap.item.url, existed: gap.existed };

  return result;
}
