/**
 * `overbridge propose add|add-comments|update|status|review|clear`: how an agent submits rules, docs, markdown and comment changes for
 * the user to approve, and how it gets the answer. JSON out; exit 1 on a refusal. `review` opens the pane in the workspace tab and
 * waits for the user, returning when every proposal is decided or the user asks for a revision.
 */
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { add, isDone, markReported, readyToReturn, resultOf, revise, type Result, Status } from "./change-proposal";
import { ApplyMode } from "./change-proposal-apply";
import { classify, CODE_REFUSAL, type Fallible, Kind, parsePatch } from "./change-proposal-classify";
import { commentPatch } from "./change-proposal-comments";
import { clearBatch, readBatch, updateBatch } from "./change-proposal-store";
import { problemWith, rowsOf } from "./comment-recommend";
import { readProposals } from "./comment-recommend-cmd";
import { OverbridgeError } from "./util";

const USAGE = [
  "usage: overbridge propose add --why <reason> (--diff <unified diff> | --patch <file>) [--applied] [--dir <folder>]",
  "       overbridge propose add-comments <proposals.json>",
  "       overbridge propose update <id> (--diff <unified diff> | --patch <file>) [--why <reason>]",
  "       overbridge propose status | review [--timeout-seconds n] | open | clear",
].join("\n");

/** The flags whose value may start with dashes: a unified diff begins `---`. */
const VALUE_FLAGS = new Set(["--why", "--patch", "--diff"]);

/** `--diff <text>` as `--diff=<text>`: a unified diff starts with `---`, which `parseArgs` would otherwise read as a flag. */
function inlineFlagValues(args: readonly string[]): string[] {
  const joined = args.reduce<{ out: readonly string[]; flag?: string }>((acc, a) => {
    if (acc.flag !== undefined) {
      return { out: [...acc.out, `${acc.flag}=${a}`] };
    }

    return VALUE_FLAGS.has(a) ? { out: acc.out, flag: a } : { out: [...acc.out, a] };
  }, { out: [] });

  return joined.flag === undefined ? [...joined.out] : [...joined.out, joined.flag];
}

const parse = <T extends Record<string, { type: "string" | "boolean" }>>(args: string[], options: T, allowPositionals = false) => parseArgs({ args: inlineFlagValues(args), options, allowPositionals, strict: true });

/** How long a `review` call waits for the user before it returns `timedOut`; it can simply be called again. */
export const DEFAULT_TIMEOUT_SECONDS = 1800;

/** How often `review` looks at the batch. */
export const REVIEW_POLL_MS = 500;

/** How long a freshly opened pane has to register itself before `review` calls it closed. */
export const UI_GRACE_MS = 15_000;

/** What the command needs from outside, so a test needs no tmux, editor or real clock. */
export interface ProposeDeps {
  meta: string;
  ws: string;
  cwd: string;
  /** The workspace's folder, when there is one. Inside it only rules, docs, markdown and comments are proposals; a target outside it takes any change, since the user approves each. */
  wsDir: string | undefined;
  repoRoot: (cwd: string) => string | undefined;
  apply: (dir: string, diff: string, mode: ApplyMode) => string | undefined;
  readFile: (path: string) => string | undefined;
  /** Shows the review pane in the workspace's tab; an error message when it cannot. */
  openReview: () => string | undefined;
  alive: (pid: number) => boolean;
  pid: number;
  now: () => number;
  sleep: (ms: number) => Promise<void>;
}

export interface ReviewResult extends Result {
  /** The user closed the pane with proposals still open. */
  closed?: boolean;
  /** The wait ran out. */
  timedOut?: boolean;
}

interface Refusal {
  problems?: string[];
}

const refuse = (error: string, extra: Refusal = {}): number => {
  console.log(JSON.stringify({ ok: false, error, ...extra }));

  return 1;
};

const inside = (dir: string, parent: string): boolean => dir === parent || dir.startsWith(parent.endsWith("/") ? parent : `${parent}/`);

interface Checked {
  dir: string;
  file: string;
  kind: Kind;
}

/** The repo, file and kind of a diff, or why it is not a proposal. `applied` says the diff is already in the tree. */
function check(deps: ProposeDeps, diff: string, applied: boolean, target?: string): Fallible<Checked> {
  const parsed = parsePatch(diff);

  if (!parsed.ok) return parsed;

  const file = parsed.value.file;
  const base = target === undefined ? deps.cwd : resolve(deps.cwd, target);
  const dir = deps.repoRoot(base) ?? base;
  const kinded = classify(file, diff);
  const inWorkspace = deps.wsDir !== undefined && inside(dir, deps.wsDir);

  if (kinded === Kind.Code && inWorkspace) return { ok: false, error: CODE_REFUSAL(file) };

  const kind = kinded === Kind.Code ? Kind.Other : kinded;

  const problem = deps.apply(dir, diff, applied ? ApplyMode.CheckRevert : ApplyMode.CheckApply);

  if (problem) return { ok: false, error: `${file}: ${applied ? "the diff is not in the tree as given" : "the diff does not apply"} (${problem}). Read the file again and send a diff against what it holds now.` };

  return { ok: true, value: { dir, file, kind } };
}

const diffOf = (deps: ProposeDeps, values: { diff?: string; patch?: string }): string => {
  if ((values.diff === undefined) === (values.patch === undefined)) throw new OverbridgeError(`give the change as --diff or --patch, not both or neither\n${USAGE}`);

  if (values.diff !== undefined) return values.diff;

  const text = deps.readFile(resolve(deps.cwd, values.patch!));

  if (text === undefined) throw new OverbridgeError(`${values.patch}: cannot read the patch file`);

  return text;
};

function addOne(deps: ProposeDeps, args: string[]): number {
  const { values } = parse(args, { why: { type: "string" }, diff: { type: "string" }, patch: { type: "string" }, applied: { type: "boolean" }, dir: { type: "string" } });

  if (!values.why?.trim()) throw new OverbridgeError(`--why is required: the user is shown it beside the diff\n${USAGE}`);

  const diff = diffOf(deps, values);
  const checked = check(deps, diff, values.applied === true, values.dir);

  if (!checked.ok) return refuse(checked.error);

  const next = updateBatch(deps.meta, deps.ws, (b) => add(b, [{ ...checked.value, why: values.why!.trim(), diff, applied: values.applied === true }]).batch);

  console.log(JSON.stringify({ ok: true, id: next.nextId - 1, kind: checked.value.kind, pending: next.proposals.filter((p) => p.status === Status.Pending).length }));

  return 0;
}

function addComments(deps: ProposeDeps, args: string[]): number {
  const [file, ...more] = args;

  if (!file || more.length) throw new OverbridgeError(USAGE);

  const dir = deps.repoRoot(deps.cwd) ?? deps.cwd;
  const { rows, dropped } = rowsOf(readProposals(resolve(deps.cwd, file)));
  const problems = rows.flatMap((r) => problemWith(r) ?? []);

  if (problems.length) return refuse("unusable proposals", { problems });

  const items = rows.map((r) => {
    const source = deps.readFile(join(dir, r.file));

    if (source === undefined) throw new OverbridgeError(`${r.file}: no such file`);

    const diff = commentPatch(source, r.file, r);
    const checked = check(deps, diff, false, dir);

    if (!checked.ok) throw new OverbridgeError(checked.error);

    return { ...checked.value, why: r.why, diff, applied: false };
  });

  if (!items.length) {
    console.log(JSON.stringify({ ok: true, ids: [], dropped }));

    return 0;
  }

  let ids: number[] = [];

  updateBatch(deps.meta, deps.ws, (b) => {
    const added = add(b, items);

    ids = added.ids;

    return added.batch;
  });

  console.log(JSON.stringify({ ok: true, ids, dropped }));

  return 0;
}

function update(deps: ProposeDeps, args: string[]): number {
  const { values, positionals } = parse(args, { why: { type: "string" }, diff: { type: "string" }, patch: { type: "string" } }, true);
  const id = Number(positionals[0]);

  if (positionals.length !== 1 || !Number.isInteger(id)) throw new OverbridgeError(USAGE);

  const old = readBatch(deps.meta, deps.ws).proposals.find((p) => p.id === id);

  if (!old) return refuse(`no proposal ${id}`);

  const diff = diffOf(deps, values);
  const parsed = parsePatch(diff);

  if (parsed.ok && parsed.value.file !== old.file) return refuse(`proposal ${id} is for ${old.file}: submit a new proposal for ${parsed.value.file}`);

  const checked = check(deps, diff, old.applied, old.dir);

  if (!checked.ok) return refuse(checked.error);

  try {
    updateBatch(deps.meta, deps.ws, (b) => revise(b, id, { diff, why: values.why?.trim() || undefined }));
  } catch (e) {
    return refuse(e instanceof Error ? e.message : String(e));
  }

  console.log(JSON.stringify({ ok: true, id, rev: old.rev + 1, kind: checked.value.kind }));

  return 0;
}

/** Waits for the user: until every proposal is decided, a note is waiting for the agent, the pane is closed or the time is up. */
export async function review(deps: ProposeDeps, timeoutSeconds: number): Promise<Fallible<ReviewResult>> {
  const first = readBatch(deps.meta, deps.ws);

  if (!first.proposals.length) return { ok: false, error: "no proposals: add some with propose_add first" };

  if (readyToReturn(first)) return { ok: true, value: finish(deps, { closed: false, timedOut: false }) };

  updateBatch(deps.meta, deps.ws, (b) => ({ ...b, waiter: deps.pid }));

  try {
    if (!first.ui || !deps.alive(first.ui)) {
      const error = deps.openReview();

      if (error) return { ok: false, error };
    }

    const started = deps.now();
    const deadline = started + timeoutSeconds * 1000;
    let seenUi = false;

    for (;;) {
      const b = readBatch(deps.meta, deps.ws);

      if (readyToReturn(b)) return { ok: true, value: finish(deps, { closed: false, timedOut: false }) };

      if (b.ui !== undefined && deps.alive(b.ui)) seenUi = true;

      const gone = seenUi ? b.ui === undefined || !deps.alive(b.ui) : deps.now() - started > UI_GRACE_MS;

      if (gone) return { ok: true, value: finish(deps, { closed: true, timedOut: false }) };

      if (deps.now() >= deadline) return { ok: true, value: finish(deps, { closed: false, timedOut: true }) };

      await deps.sleep(REVIEW_POLL_MS);
    }
  } finally {
    updateBatch(deps.meta, deps.ws, (b) => {
      const { waiter: _waiter, ...rest } = b;

      return rest;
    });
  }
}

/** The result the call returns; the notes it carries count as delivered. */
function finish(deps: ProposeDeps, flags: { closed: boolean; timedOut: boolean }): ReviewResult {
  const result = resultOf(readBatch(deps.meta, deps.ws));

  updateBatch(deps.meta, deps.ws, markReported);

  const out: ReviewResult = { ...result };

  if (flags.closed) out.closed = true;

  if (flags.timedOut) out.timedOut = true;

  return out;
}

/** `overbridge propose ...`. */
export async function proposeCommand(args: string[], deps: ProposeDeps): Promise<number> {
  const [verb, ...rest] = args;

  switch (verb) {
    case "add":
      return addOne(deps, rest);
    case "add-comments":
      return addComments(deps, rest);
    case "update":
      return update(deps, rest);
    case "status": {
      const b = readBatch(deps.meta, deps.ws);

      console.log(JSON.stringify({ ...resultOf(b), proposals: b.proposals.map((p) => ({ id: p.id, status: p.status, kind: p.kind, file: p.file, rev: p.rev })) }));

      return 0;
    }

    case "open": {
      const error = deps.openReview();

      if (error) return refuse(error);

      console.log(JSON.stringify({ ok: true }));

      return 0;
    }

    case "clear": {
      if (!isDone(readBatch(deps.meta, deps.ws))) return refuse("proposals are still open: review them first");

      clearBatch(deps.meta, deps.ws);
      console.log(JSON.stringify({ ok: true }));

      return 0;
    }

    case "review": {
      const { values } = parseArgs({ args: rest, options: { "timeout-seconds": { type: "string" } }, strict: true });
      const seconds = values["timeout-seconds"] === undefined ? DEFAULT_TIMEOUT_SECONDS : Number(values["timeout-seconds"]);

      if (!Number.isFinite(seconds) || seconds < 1) throw new OverbridgeError("--timeout-seconds takes a number of seconds, such as 600");

      const out = await review(deps, seconds);

      if (!out.ok) return refuse(out.error);

      console.log(JSON.stringify(out.value));

      return 0;
    }

    default:
      throw new OverbridgeError(USAGE);
  }
}
