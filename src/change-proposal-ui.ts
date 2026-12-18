/**
 * The review pane of `overbridge propose`, pure: the keys and the screen. It shows one proposal at a time with its diff; the tty loop
 * (`crates/ob-propose-ui`) is the Rust pane; this stays for the local review pane.
 */
import { type Batch, type ChangeProposal, nextPending, progressOf, resultOf, Status, isDone, unreported } from "./change-proposal";
import { clipAnsi, type ViewerInput } from "./diff-viewer";
import { bold, COLORS, colorize, dim } from "./term";
import { paintSegs, wordSegments } from "./word-diff";

type UiMode = "review" | "note";

export interface UiState {
  /** The proposal on screen: the id, or undefined when none is pending. */
  cur?: number;
  top: number;
  mode: UiMode;
  /** The text typed so far in `note` mode. */
  input: string;
}

export type UiAction = { kind: "none" } | { kind: "approve" } | { kind: "deny" } | { kind: "edit" } | { kind: "change"; note: string } | { kind: "quit" };

export interface UiStep {
  state: UiState;
  action: UiAction;
}

const FOOTER = "y approve  n deny  c change  e edit  j/k scroll  q close";

export const initialUi = (): UiState => ({ top: 0, mode: "review", input: "" });

const NONE: UiAction = { kind: "none" };

/** The proposal the state points at, if it is still pending. */
export const currentOf = (state: UiState, batch: Batch): ChangeProposal | undefined => batch.proposals.find((p) => p.id === state.cur && p.status === Status.Pending);

/** Moves to the next pending proposal when the current one is gone (decided, or revised away), resetting the scroll. */
export function settle(state: UiState, batch: Batch): UiState {
  if (currentOf(state, batch)) return state;

  const next = nextPending(batch, state.cur ?? 0);

  return { ...state, cur: next?.id, top: 0, mode: "review", input: "" };
}

const printable = (key: string): boolean => [...key].length === 1 && key >= " " && !(key >= "\x7f" && key <= "\x9f");

export const NoteStep = { Typing: "typing", Cancel: "cancel", Submit: "submit" } as const;

export type NoteStep = (typeof NoteStep)[keyof typeof NoteStep];

export interface NoteResult {
  text: string;
  step: NoteStep;
}

export function stepNote(text: string, key: string): NoteResult {
  if (key === "escape" || key === "ctrl-c") {
    return { text: "", step: NoteStep.Cancel };
  }

  if (key === "enter") {
    return { text, step: NoteStep.Submit };
  }

  if (key === "\x7f" || key === "\b") {
    return { text: [...text].slice(0, -1).join(""), step: NoteStep.Typing };
  }

  return { text: printable(key) ? text + key : text, step: NoteStep.Typing };
}

interface KeyActionTable {
  readonly [key: string]: UiAction;
}

const KEY_ACTIONS: KeyActionTable = {
  y: { kind: "approve" },
  n: { kind: "deny" },
  e: { kind: "edit" },
  q: { kind: "quit" },
  "ctrl-c": { kind: "quit" },
  escape: { kind: "quit" },
};

interface ScrollKeyTable {
  readonly [key: string]: (top: number, ctx: { body: number; height: number }) => number;
}

const SCROLL_KEYS: ScrollKeyTable = {
  j: (top) => top + 1,
  down: (top) => top + 1,
  k: (top) => top - 1,
  up: (top) => top - 1,
  pgdn: (top, ctx) => top + ctx.height - 1,
  pgup: (top, ctx) => top - ctx.height + 1,
  halfdown: (top, ctx) => top + Math.floor(ctx.height / 2),
  halfup: (top, ctx) => top - Math.floor(ctx.height / 2),
  home: () => 0,
  end: (_top, ctx) => ctx.body,
};

/** One key typed while the change note is open. */
function stepNoteMode(state: UiState, key: string): UiStep {
  const note = stepNote(state.input, key);

  if (note.step === NoteStep.Cancel) {
    return { state: { ...state, mode: "review", input: "" }, action: NONE };
  }

  if (note.step === NoteStep.Submit) {
    return state.input.trim() ? { state: { ...state, mode: "review", input: "" }, action: { kind: "change", note: state.input.trim() } } : { state, action: NONE };
  }

  return { state: note.text === state.input ? state : { ...state, input: note.text }, action: NONE };
}

/** One input applied to the state: the new state and what to do about it. `body` is the diff's line count, `height` the rows it has. */
export function stepUi(state: UiState, input: ViewerInput, ctx: { body: number; height: number }): UiStep {
  const scroll = (to: number): UiState => ({ ...state, top: Math.max(0, Math.min(to, ctx.body - ctx.height)) });

  if (input.kind === "wheel") return { state: scroll(state.top + input.lines), action: NONE };

  if (input.kind !== "key") return { state, action: NONE };

  const key = input.key;

  if (state.mode === "note") return stepNoteMode(state, key);

  if (key === "c") return { state: { ...state, mode: "note", input: "" }, action: NONE };

  const action = Object.hasOwn(KEY_ACTIONS, key) ? KEY_ACTIONS[key] : undefined;

  if (action) return { state, action };

  const to = Object.hasOwn(SCROLL_KEYS, key) ? SCROLL_KEYS[key] : undefined;

  return to ? { state: scroll(to(state.top, ctx)), action: NONE } : { state, action: NONE };
}

/** `text` with every control character but tab shown as a dot: text from the agent must not move the cursor, hide itself or recolour the screen. */
export const safe = (text: string): string => [...text].map((c) => ((c.charCodeAt(0) < 32 && c !== "\t") || (c.charCodeAt(0) >= 127 && c.charCodeAt(0) < 160) ? "·" : c)).join("");

export function colorDiffLine(l: string): string {
  if (l.startsWith("@@")) {
    return colorize(l, "cyan");
  }

  if (/^(diff --git|index |--- |\+\+\+ |new file|deleted file)/.test(l)) {
    return dim(l);
  }

  return l.startsWith("+") ? colorize(l, "green") : l.startsWith("-") ? colorize(l, "red") : l;
}

/** A `--- ` line is a file header only when a `+++ ` line follows it; a removed line whose own text starts with `--` is not. */
const isRemoved = (lines: readonly string[], i: number) => lines[i]!.startsWith("-") && !(lines[i]!.startsWith("--- ") && lines[i + 1]?.startsWith("+++ "));

const isAdded = (lines: readonly string[], i: number) => lines[i]!.startsWith("+") && !(lines[i]!.startsWith("+++ ") && lines[i - 1]?.startsWith("--- "));

/**
 * Diff lines coloured as `colorDiffLine` does, except that a removed line and the added line that replaces it (the nth of a run
 * of removals against the nth of the run of additions after it) show only their changed words bold, the rest dim.
 */
export function colorDiffLines(lines: readonly string[]): string[] {
  const out = lines.map(colorDiffLine);

  for (let i = 0; i < lines.length; i++) {
    if (!isRemoved(lines, i)) continue;

    let end = i;

    while (end < lines.length && isRemoved(lines, end)) end++;

    let stop = end;

    while (stop < lines.length && isAdded(lines, stop)) stop++;

    for (let k = 0; k < Math.min(end - i, stop - end); k++) {
      const pair = wordSegments(lines[i + k]!.slice(1), lines[end + k]!.slice(1));

      if (!pair) continue;

      out[i + k] = `\x1b[${COLORS.red}m-\x1b[0m${paintSegs(pair.old, `\x1b[${COLORS.red}m`)}`;
      out[end + k] = `\x1b[${COLORS.green}m+\x1b[0m${paintSegs(pair.new, `\x1b[${COLORS.green}m`)}`;
    }

    i = stop - 1;
  }

  return out;
}

/** The diff as the pane draws it: headers dim, hunk heads cyan, additions green, removals red, an edited line's changed words bold. */
function diffLines(p: ChangeProposal): string[] {
  return colorDiffLines(p.diff.replace(/\r?\n$/, "").split("\n").map(safe));
}

/** The header rows: the place, the kind and file, and the agent's reason. */
function headerRows(batch: Batch, p: ChangeProposal): string[] {
  const { n, m } = progressOf(batch, p);
  const done = batch.proposals.filter((q) => q.status !== Status.Pending && q.status !== Status.Changed).length;
  const rows = [`${bold(`propose ${n} of ${m}`)}${dim(` · ${done} decided · ${p.kind} · ${safe(p.file)}${p.rev ? ` · revision ${p.rev}` : ""}${p.applied ? " · already in the tree" : ""}`)}`, dim(`why: ${safe(p.why)}`)];

  if (p.error) rows.push(colorize(`could not apply: ${safe(p.error)}`, "red"));

  return rows;
}

/** What the user sees when nothing is pending: a proposal waiting for the agent's revision, or the summary. */
function restLines(batch: Batch): string[] {
  const r = resultOf(batch);

  if (isDone(batch)) {
    const rows = [bold("all proposals decided"), "", r.summary, ""];

    for (const p of batch.proposals) rows.push(`  ${p.id}. ${p.status.padEnd(8)} ${p.kind.padEnd(8)} ${safe(p.file)}${p.note ? ` — ${safe(p.note)}` : ""}`);

    return [...rows, "", dim("the agent has the result; press any key to close")];
  }

  const waiting = batch.proposals.filter((p) => p.status === Status.Changed);

  return [bold("waiting for the agent to revise"), "", ...waiting.map((p) => `  ${p.id}. ${safe(p.file)} — ${safe(p.note ?? "")}${unreported(batch).includes(p) ? "" : dim("  (sent)")}`), "", dim("the revised proposal appears here when the agent submits it")];
}

/** The body: the diff of the current proposal, or the resting screen. */
export const bodyOf = (batch: Batch, p: ChangeProposal | undefined): string[] => (p ? diffLines(p) : restLines(batch));

/** The whole screen as `rows` lines of at most `cols` columns. */
export function screen(state: UiState, batch: Batch, size: { rows: number; cols: number }): string[] {
  const p = currentOf(state, batch);
  const head = p ? headerRows(batch, p) : [bold("propose")];
  const height = Math.max(1, size.rows - head.length - 1);
  const body = bodyOf(batch, p);
  const foot = state.mode === "note" ? `change> ${state.input}█   Enter sends it to the agent, Esc cancels` : p ? FOOTER : "";

  const out = [...head, ...Array.from({ length: height }, (_, i) => body[state.top + i] ?? ""), dim(foot)];

  return out.map((l) => clipAnsi(l, size.cols));
}

/** Rows the diff has room for under the header on a screen of `rows` lines. */
export const bodyHeight = (rows: number, p: ChangeProposal | undefined, batch: Batch): number => Math.max(1, rows - (p ? headerRows(batch, p).length : 1) - 1);
