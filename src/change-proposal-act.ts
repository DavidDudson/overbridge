/**
 * What each key of the review pane does to the tree and the batch. Everything that touches the world is injected, so the tests
 * run it with a fake git, editor and agent pane.
 */
import { join } from "node:path";
import { type Batch, type ChangeProposal, decide, type Decision, Status } from "./change-proposal";
import { ApplyMode } from "./change-proposal-apply";
import { parsePatch } from "./change-proposal-classify";
import { readBatch, updateBatch } from "./change-proposal-store";
import type { UiAction } from "./change-proposal-ui";

export interface ActDeps {
  meta: string;
  ws: string;
  /** Runs the diff against the repo; an error message, or undefined. */
  apply: (dir: string, diff: string, mode: ApplyMode) => string | undefined;
  /** Opens the editor at the line and waits; an error message, or undefined. The pane's screen is given up while it runs. */
  edit: (abs: string, line: number) => string | undefined;
  alive: (pid: number) => boolean;
  /** Types the text into the workspace agent's pane; false when it could not. */
  type: (text: string) => boolean;
}

/** The message an agent with no waiting review call gets typed into its pane. */
const reviseMessage = (id: number, file: string, note: string): string =>
  `The user wants proposal ${id} (${file}) changed: ${note}. Revise it with the propose_update tool, then call propose_review again.`;

interface Ctx {
  deps: ActDeps;
  p: ChangeProposal;
  set: (d: Decision, undo?: ApplyMode) => Batch | undefined;
}

const pending = (error: string, applied?: boolean): Decision => (applied === undefined ? { status: Status.Pending, error } : { status: Status.Pending, error, applied });

function approve({ deps, p, set }: Ctx): Batch | undefined {
  const error = p.applied ? undefined : deps.apply(p.dir, p.diff, ApplyMode.Apply);

  return set(error ? pending(error) : { status: Status.Approved, applied: true }, p.applied || error ? undefined : ApplyMode.Revert);
}

function deny({ deps, p, set }: Ctx): Batch | undefined {
  const error = p.applied ? deps.apply(p.dir, p.diff, ApplyMode.Revert) : undefined;

  return set(error ? pending(error) : { status: Status.Denied, applied: false }, p.applied && !error ? ApplyMode.Apply : undefined);
}

function edit({ deps, p, set }: Ctx): Batch | undefined {
  const parsed = parsePatch(p.diff);

  if (!parsed.ok) return set(pending(parsed.error));

  const failed = p.applied ? undefined : deps.apply(p.dir, p.diff, ApplyMode.Apply);

  if (failed) return set(pending(failed));

  const error = deps.edit(join(p.dir, p.file), parsed.value.firstChange);

  return set(error ? pending(error, true) : { status: Status.Edited, applied: true }, p.applied ? undefined : ApplyMode.Revert);
}

function change({ deps, p, set }: Ctx, read: Batch, id: number, note: string): Batch | undefined {
  const waiting = read.waiter !== undefined && deps.alive(read.waiter);
  const sent = waiting ? false : deps.type(reviseMessage(id, p.file, note));

  // a waiting review call returns the note itself; otherwise it is typed into the agent's pane, and only then is it delivered
  return set({ status: Status.Changed, note, reported: sent });
}

/** Applies `action` to proposal `id` as it stands at revision `rev`; a proposal the agent revised meanwhile is left alone. */
export function act(deps: ActDeps, id: number, rev: number, action: UiAction): Batch | undefined {
  const { meta, ws } = deps;
  const current = (b: Batch) => b.proposals.find((p) => p.id === id && p.rev === rev && p.status === Status.Pending);
  const read = readBatch(meta, ws);
  const p = current(read);

  if (!p) return undefined;

  const set = (d: Decision, undo?: ApplyMode) => {
    let stale = false;

    const next = updateBatch(meta, ws, (b) => {
      stale = !current(b);

      return stale ? b : decide(b, id, d);
    });

    // the agent revised the proposal while its diff was being applied: take that diff back out so the tree matches the batch
    if (stale && undo !== undefined) deps.apply(p.dir, p.diff, undo);

    return next;
  };

  const ctx: Ctx = { deps, p, set };

  switch (action.kind) {
    case "approve":
      return approve(ctx);

    case "deny":
      return deny(ctx);

    case "edit":
      return edit(ctx);

    case "change":
      return change(ctx, read, id, action.note);

    default:
      return undefined;
  }
}
