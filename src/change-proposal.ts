/**
 * `overbridge propose`: the human approval gate for rules, docs, markdown and comment changes. An agent submits each change as a
 * unified diff; the user steps through them (y approve, n deny, c ask for a revision, e edit by hand) and the agent gets a structured
 * result saying what to commit. This is the pure model: the batch, its transitions and the result. Not `proposal.ts`, which is the
 * root config.yml's own proposal channel.
 */
import type { Kind } from "./change-proposal-classify";

export const Status = { Pending: "pending", Approved: "approved", Denied: "denied", Changed: "changed", Edited: "edited" } as const;

export type Status = (typeof Status)[keyof typeof Status];

export interface ChangeProposal {
  id: number;
  /** The repo's worktree, absolute. */
  dir: string;
  /** Path inside `dir`. */
  file: string;
  kind: Kind;
  why: string;
  diff: string;
  /** The diff is already in the working tree: approving keeps it, denying reverts it. Otherwise approving applies it and denying drops it. */
  applied: boolean;
  status: Status;
  /** Bumped by each revision. */
  rev: number;
  /** The user's words with `changed`. */
  note?: string;
  /** The note has reached the agent, through a waiting review call or typed into its pane. */
  reported?: boolean;
  /** Why the last approve or edit failed; the proposal stays pending. */
  error?: string;
}

export interface Batch {
  v: 1;
  nextId: number;
  proposals: ChangeProposal[];
  /** The pid of a `propose review` call waiting on the user. */
  waiter?: number;
  /** The pid of the review pane. */
  ui?: number;
}

export const emptyBatch = (): Batch => ({ v: 1, nextId: 1, proposals: [] });

export interface NewProposal {
  dir: string;
  file: string;
  kind: Kind;
  why: string;
  diff: string;
  applied: boolean;
}

export const isOpen = (p: ChangeProposal): boolean => p.status === Status.Pending || p.status === Status.Changed;

/** Whether nothing is left for the user or the agent to do. */
export const proposalsText = (n: number): string => `${n} proposal${n === 1 ? "" : "s"}`;

export const isDone = (b: Batch): boolean => !b.proposals.some(isOpen);

/** An empty batch that still knows the open review pane and the waiting call. */
function restarted(batch: Batch): Batch {
  const fresh = emptyBatch();

  if (batch.ui !== undefined) fresh.ui = batch.ui;

  if (batch.waiter !== undefined) fresh.waiter = batch.waiter;

  return fresh;
}

/** The new batch and the ids given to the proposals just added. */
export interface Added {
  batch: Batch;
  ids: number[];
}

/** A batch whose proposals are all decided starts over when the next one is added, so the numbers restart and an old result never mixes in. The open review pane and waiting call stay known. */
export function add(batch: Batch, items: readonly NewProposal[]): Added {
  const base = batch.proposals.length && isDone(batch) ? restarted(batch) : batch;
  let next = base.nextId;
  const added = items.map((i): ChangeProposal => ({ ...i, id: next++, status: Status.Pending, rev: 0 }));

  return { batch: { ...base, nextId: next, proposals: [...base.proposals, ...added] }, ids: added.map((p) => p.id) };
}

const mapOne = (b: Batch, id: number, f: (p: ChangeProposal) => ChangeProposal): Batch => {
  if (!b.proposals.some((p) => p.id === id)) throw new Error(`no proposal ${id} (have ${b.proposals.map((p) => p.id).join(", ") || "none"})`);

  return { ...b, proposals: b.proposals.map((p) => (p.id === id ? f(p) : p)) };
};

/** The agent's revised diff for a proposal the user asked to change: pending again, at the back of the queue by its id order. */
export function revise(batch: Batch, id: number, change: { diff: string; why?: string; applied?: boolean }): Batch {
  return mapOne(batch, id, (p) => {
    if (p.status !== Status.Changed && p.status !== Status.Pending) throw new Error(`proposal ${id} is ${p.status}: only a pending or changed proposal can be revised`);

    const { note: _note, reported: _reported, error: _error, ...rest } = p;

    return { ...rest, diff: change.diff, why: change.why ?? p.why, applied: change.applied ?? p.applied, status: Status.Pending, rev: p.rev + 1 };
  });
}

export interface Decision {
  status: Status;
  note?: string;
  error?: string;
  applied?: boolean;
  reported?: boolean;
}

/** Records what the user did. A failure (`error`) leaves the proposal pending. A proposal that is not pending is already settled and comes back as it is, so a second decision cannot undo the first. */
export function decide(batch: Batch, id: number, d: Decision): Batch {
  return mapOne(batch, id, (p) => {
    if (p.status !== Status.Pending) return p;

    const { error: _error, ...rest } = p;
    const next: ChangeProposal = { ...rest, status: d.error ? Status.Pending : d.status, applied: d.applied ?? p.applied };

    if (d.note !== undefined) next.note = d.note;

    if (d.reported !== undefined) next.reported = d.reported;

    if (d.error) next.error = d.error;

    return next;
  });
}

/** Marks the notes of the changed proposals as delivered. */
export const markReported = (b: Batch): Batch => ({ ...b, proposals: b.proposals.map((p) => (p.status === Status.Changed ? { ...p, reported: true } : p)) });

/** The proposal to show: the first pending one after `after`, wrapping round to the first. */
export function nextPending(b: Batch, after = 0): ChangeProposal | undefined {
  const pending = b.proposals.filter((p) => p.status === Status.Pending);

  return pending.find((p) => p.id > after) ?? pending[0];
}

/** "2 of 5": the proposal's place among all of them. */
export interface Progress {
  n: number;
  m: number;
}

export const progressOf = (b: Batch, p: ChangeProposal): Progress => ({ n: b.proposals.findIndex((q) => q.id === p.id) + 1, m: b.proposals.length });

/** Notes the agent has not seen yet. */
export const unreported = (b: Batch): ChangeProposal[] => b.proposals.filter((p) => p.status === Status.Changed && !p.reported);

/** Whether a waiting `propose review` call has something to return: every proposal decided, or a note the agent has not seen. */
export const readyToReturn = (b: Batch): boolean => b.proposals.length > 0 && (isDone(b) || unreported(b).length > 0);

export interface Result {
  ok: true;
  /** Nothing is pending or waiting on a revision. */
  done: boolean;
  total: number;
  approved: number[];
  denied: number[];
  /** The user asked for a revision: revise each with `propose update`, then review again. */
  changed: { id: number; file: string; note: string }[];
  edited: number[];
  pending: number[];
  /** What to commit: the files an approved or edited proposal left changed, per repo. A denied applied change is reverted, so it is not listed. */
  commit: { dir: string; files: string[] }[];
  summary: string;
}

const ids = (b: Batch, s: Status) => b.proposals.filter((p) => p.status === s).map((p) => p.id);

/** The structured result a `propose review` call returns, and `propose status`. */
export function resultOf(b: Batch): Result {
  const approved = ids(b, Status.Approved);
  const denied = ids(b, Status.Denied);
  const edited = ids(b, Status.Edited);
  const pending = ids(b, Status.Pending);
  const changed = b.proposals.filter((p) => p.status === Status.Changed).map((p) => ({ id: p.id, file: p.file, note: p.note ?? "" }));
  const kept = b.proposals.filter((p) => p.status === Status.Approved || p.status === Status.Edited);
  const dirs = [...new Set(kept.map((p) => p.dir))];

  const commit = dirs.map((dir) => ({ dir, files: [...new Set(kept.filter((p) => p.dir === dir).map((p) => p.file))] }));

  const parts = [`${approved.length} approved`, `${edited.length} edited`, `${denied.length} denied`, `${changed.length} to revise`, `${pending.length} pending`];

  return { ok: true, done: isDone(b), total: b.proposals.length, approved, denied, changed, edited, pending, commit, summary: `${b.proposals.length} proposals: ${parts.join(", ")}` };
}
