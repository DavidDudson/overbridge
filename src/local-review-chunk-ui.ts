import { colorDiffLine, NoteStep, safe, stepNote } from "./change-proposal-ui";
import { clipAnsi, type ViewerInput } from "./viewer-input";
import { type Chunk, chunkKey, ChunkKind, riskOf } from "./local-review-chunks";
import type { RiskMark } from "./state";
import { bold, colorize, dim, plural } from "./term";

const ChunkMode = { Review: "review", Note: "note" } as const;

type ChunkMode = (typeof ChunkMode)[keyof typeof ChunkMode];

export interface ChunkUi {
  at: number;
  top: number;
  mode: ChunkMode;
  input: string;
  notes: ReadonlyMap<string, string>;
}

export const ChunkAction = { None: "none", Approve: "approve", Send: "send", Back: "back", Reload: "reload" } as const;

export type ChunkAction = (typeof ChunkAction)[keyof typeof ChunkAction];

export interface ChunkStep {
  state: ChunkUi;
  action: ChunkAction;
  notice?: string;
}

export interface ChunkCtx {
  chunks: readonly Chunk[];
  risks: readonly RiskMark[];
  height: number;
}

const CHUNK_FOOTER = "]/[ chunk  }/{ risky  j/k scroll  c note  s send notes  y approve and ship  r reload  q back";

export const initialChunkUi = (notes: ReadonlyMap<string, string> = new Map()): ChunkUi => ({ at: 0, top: 0, mode: ChunkMode.Review, input: "", notes });


const noteOf = (state: ChunkUi, chunk: Chunk | undefined): string | undefined => (chunk ? state.notes.get(chunkKey(chunk)) : undefined);

export const notesIn = (state: ChunkUi, chunks: readonly Chunk[]): { chunk: Chunk; note: string }[] => chunks.flatMap((chunk) => {
  const note = noteOf(state, chunk);

  return note ? [{ chunk, note }] : [];
});

const bodyOf = (chunk: Chunk | undefined): string[] => (chunk ? chunk.lines.map(safe) : []);

const lastTop = (chunk: Chunk | undefined, height: number): number => Math.max(0, bodyOf(chunk).length - height);

const Landing = { Start: "start", End: "end" } as const;

type Landing = (typeof Landing)[keyof typeof Landing];

function goTo(state: ChunkUi, ctx: ChunkCtx, at: number, landing: Landing = Landing.Start): ChunkUi {
  const last = Math.max(0, ctx.chunks.length - 1);
  const to = Math.max(0, Math.min(at, last));

  return { ...state, at: to, top: landing === Landing.End ? lastTop(ctx.chunks[to], ctx.height) : 0 };
}

function scroll(state: ChunkUi, ctx: ChunkCtx, lines: number): ChunkUi {
  const max = lastTop(ctx.chunks[state.at], ctx.height);
  const top = state.top + lines;

  if (top > max) {
    return state.top >= max && state.at < ctx.chunks.length - 1 ? goTo(state, ctx, state.at + 1) : { ...state, top: max };
  }

  if (top < 0) {
    return state.top <= 0 && state.at > 0 ? goTo(state, ctx, state.at - 1, Landing.End) : { ...state, top: 0 };
  }

  return { ...state, top };
}

const riskyIndexes = (ctx: Pick<ChunkCtx, "chunks" | "risks">): number[] => ctx.chunks.flatMap((c, i) => (riskOf(c, ctx.risks) ? [i] : []));

const Direction = { Forward: "forward", Backward: "backward" } as const;

type Direction = (typeof Direction)[keyof typeof Direction];

function jumpRisky(state: ChunkUi, ctx: ChunkCtx, direction: Direction): ChunkStep {
  const risky = riskyIndexes(ctx);

  if (!risky.length) {
    return { state, action: ChunkAction.None, notice: "the agent marked no chunk as risky" };
  }

  const next = direction === Direction.Forward ? (risky.find((i) => i > state.at) ?? risky[0]!) : (risky.findLast((i) => i < state.at) ?? risky.at(-1)!);

  return { state: goTo(state, ctx, next), action: ChunkAction.None };
}

function withNote(state: ChunkUi, chunk: Chunk | undefined, text: string): ChunkUi {
  const notes = new Map(state.notes);

  if (chunk && text) {
    notes.set(chunkKey(chunk), text);
  } else if (chunk) {
    notes.delete(chunkKey(chunk));
  }

  return { ...state, mode: ChunkMode.Review, input: "", notes };
}

function stepNoteMode(state: ChunkUi, key: string, chunk: Chunk | undefined): ChunkStep {
  const note = stepNote(state.input, key);

  if (note.step === NoteStep.Cancel) {
    return { state: { ...state, mode: ChunkMode.Review, input: "" }, action: ChunkAction.None };
  }

  if (note.step === NoteStep.Submit) {
    return { state: withNote(state, chunk, note.text.trim()), action: ChunkAction.None };
  }

  return { state: { ...state, input: note.text }, action: ChunkAction.None };
}

function noteTarget(state: ChunkUi, ctx: ChunkCtx): ChunkStep {
  const chunk = ctx.chunks[state.at];

  if (!chunk || chunk.kind === ChunkKind.Error) {
    return { state, action: ChunkAction.None, notice: chunk ? "a note needs a chunk of the diff, not a failed load: r reloads" : "" };
  }

  return { state: { ...state, mode: ChunkMode.Note, input: noteOf(state, chunk) ?? "" }, action: ChunkAction.None };
}

function approveStep(state: ChunkUi, ctx: ChunkCtx): ChunkStep {
  const unsent = notesIn(state, ctx.chunks).length;

  if (ctx.chunks.some((c) => c.kind === ChunkKind.Error)) {
    return { state, action: ChunkAction.None, notice: "part of the diff did not load, so it cannot be approved: r reloads" };
  }

  if (unsent) {
    return { state, action: ChunkAction.None, notice: `${plural(unsent, "unsent note")}: s sends them, or clear each with c and an empty line` };
  }

  return { state, action: ChunkAction.Approve };
}

type KeyStep = (state: ChunkUi, ctx: ChunkCtx) => ChunkStep;

const none = (s: ChunkUi): ChunkStep => ({ state: s, action: ChunkAction.None });
const act = (action: ChunkAction): KeyStep => (state) => ({ state, action });
const scrollBy = (lines: (ctx: ChunkCtx) => number): KeyStep => (state, ctx) => none(scroll(state, ctx, lines(ctx)));
const goToAt = (at: (state: ChunkUi, ctx: ChunkCtx) => number): KeyStep => (state, ctx) => none(goTo(state, ctx, at(state, ctx)));
const page = (ctx: ChunkCtx) => Math.max(1, ctx.height - 1);

const sendStep: KeyStep = (state, ctx) => (notesIn(state, ctx.chunks).length ? { state, action: ChunkAction.Send } : { state, action: ChunkAction.None, notice: "no notes to send: c adds one to this chunk" });

const KEY_STEPS = new Map<string, KeyStep>(Object.entries({
  "]": goToAt((s) => s.at + 1),
  "[": goToAt((s) => s.at - 1),
  "}": (state, ctx) => jumpRisky(state, ctx, Direction.Forward),
  "{": (state, ctx) => jumpRisky(state, ctx, Direction.Backward),
  j: scrollBy(() => 1),
  down: scrollBy(() => 1),
  k: scrollBy(() => -1),
  up: scrollBy(() => -1),
  pgdn: scrollBy(page),
  " ": scrollBy(page),
  pgup: scrollBy((ctx) => -page(ctx)),
  home: goToAt(() => 0),
  g: goToAt(() => 0),
  end: goToAt((_, ctx) => ctx.chunks.length - 1),
  G: goToAt((_, ctx) => ctx.chunks.length - 1),
  c: noteTarget,
  s: sendStep,
  y: approveStep,
  r: act(ChunkAction.Reload),
  q: act(ChunkAction.Back),
  escape: act(ChunkAction.Back),
  "ctrl-c": act(ChunkAction.Back),
}));

export function stepChunks(state: ChunkUi, input: ViewerInput, ctx: ChunkCtx): ChunkStep {
  if (input.kind === "drag" || input.kind === "release" || input.kind === "click") return none(state);

  if (input.kind === "wheel") {
    return state.mode === ChunkMode.Note ? none(state) : none(scroll(state, ctx, input.lines));
  }

  if (state.mode === ChunkMode.Note) {
    return stepNoteMode(state, input.key, ctx.chunks[state.at]);
  }

  return (KEY_STEPS.get(input.key) ?? none)(state, ctx);
}

export interface ChunkHead {
  ws: string;
  summary: string;
}

function headerRows(state: ChunkUi, ctx: ChunkCtx, head: ChunkHead): string[] {
  const chunk = ctx.chunks[state.at];
  const risky = riskyIndexes(ctx).length;
  const counts = [`chunk ${ctx.chunks.length ? state.at + 1 : 0} of ${ctx.chunks.length}`, `${risky} risky`, plural(notesIn(state, ctx.chunks).length, "note")].join(" · ");
  const rows = [`${bold(`local review · ${safe(head.ws)}`)}${dim(` · ${counts} · ${safe(head.summary)}`)}`];

  if (!chunk) {
    return rows;
  }

  rows.push(chunk.kind === ChunkKind.Error ? colorize(safe(chunk.header), "red") : `${bold(safe(`${chunk.repo}/${chunk.file}`))} ${chunk.kind === ChunkKind.Hunk ? colorize(safe(chunk.header), "cyan") : dim(safe(chunk.header))}`);
  const risk = riskOf(chunk, ctx.risks);

  if (risk) {
    rows.push(colorize(`⚠ risk: ${safe(risk.why)}`, "yellow"));
  }

  const note = noteOf(state, chunk);

  if (note) {
    rows.push(colorize(`✎ note: ${safe(note)}`, "purple"));
  }

  return rows;
}

const EMPTY_REVIEW = "no committed changes against the branch base";

export function chunkScreen(state: ChunkUi, ctx: Omit<ChunkCtx, "height">, head: ChunkHead, size: { rows: number; cols: number }, notice = ""): string[] {
  const head0 = headerRows(state, { ...ctx, height: 0 }, head);
  const height = chunkBodyHeight(state, ctx, head, size.rows);
  const chunk = ctx.chunks[state.at];
  const body = chunk ? bodyOf(chunk).map(colorDiffLine) : [dim(EMPTY_REVIEW)];
  const foot = state.mode === ChunkMode.Note ? `note> ${state.input}█   Enter keeps it (empty clears), Esc cancels` : notice || CHUNK_FOOTER;
  const footer = notice && state.mode !== ChunkMode.Note ? bold(foot) : dim(foot);

  return [...head0, ...Array.from({ length: height }, (_, i) => body[state.top + i] ?? ""), footer].map((l) => clipAnsi(l, size.cols));
}

export const chunkBodyHeight = (state: ChunkUi, ctx: Omit<ChunkCtx, "height">, head: ChunkHead, rows: number): number => Math.max(1, rows - headerRows(state, { ...ctx, height: 0 }, head).length - 1);
