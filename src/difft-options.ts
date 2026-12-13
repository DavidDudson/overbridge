/**
 * What `difft` is told in the full diff views, apart from layout: the lines of context the repo's `diff.context` asks for, and
 * whether comment-only changes are left out (zero-comments mode, unless a comment is up for review).
 */
import { existsSync } from "node:fs";
import { type Batch, isOpen } from "./change-proposal";
import { Kind } from "./change-proposal-classify";
import { readBatch } from "./change-proposal-store";
import { metaDir } from "./paths";
import type { DiffConfig } from "./project-config";
import { ignoresComments } from "./zero-comments";
import { zeroCommentsMarker } from "./zero-comments-nudge";

export interface DifftOptions {
  /** Lines of context round a change (`DFT_CONTEXT`); difft's own default when unset. */
  context?: number;
  /** Leave comment-only changes out (`DFT_IGNORE_COMMENTS`). */
  ignoreComments?: boolean;
}

/** Whether `batch` has a comment proposal waiting for the user. */
export const hasOpenComments = (batch: Batch): boolean => batch.proposals.some((p) => p.kind === Kind.Comments && isOpen(p));

/** Whether `ws` has a comment proposal waiting for the user: the review shows comments, so the diff must too. */
export function proposingComments(ws: string): boolean {
  try {
    return hasOpenComments(readBatch(metaDir(), ws));
  } catch {
    // an unreadable batch may hold a comment proposal: show comments
    return true;
  }
}

/** Whether `ws`'s full diffs leave comment-only changes out. */
export const ignoreCommentsFor = (ws: string): boolean => ignoresComments(existsSync(zeroCommentsMarker(metaDir(), ws)), proposingComments(ws));

/** The options for one repo's full diff: its context setting (the relaxed one when `relaxed`), and comments left out when `ignoreComments`. */
export const difftOptions = (settings: DiffConfig, relaxed: boolean, ignoreComments: boolean): DifftOptions => ({ context: relaxed ? settings.relaxedContext : settings.context, ignoreComments });
