import { colorDiffLine, NoteStep, safe, stepNote } from "./change-proposal-ui";
import { clipAnsi, type ViewerInput } from "./diff-viewer";
import { type Chunk, ChunkKind, riskOf } from "./local-review-chunks";
import type { RiskMark } from "./state";
import { bold, colorize, dim } from "./term";

export const ChunkMode = { Review: "review", Note: "note" } as const;

export type ChunkMode = (typeof ChunkMode)[keyof typeof ChunkMode];

export interface ChunkUi {
  at: number;
  top: number;
  mode: ChunkMode;
  input: string;
  notes: ReadonlyMap<number, string>;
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

export const CHUNK_FOOTER = "]/[ chunk  }/{ risky  j/k scroll  c note  s send notes  y approve and ship  r reload  q back";

export const initialChunkUi = (): ChunkUi => ({ at: 0, top: 0, mode: ChunkMode.Review, input: "", notes: new Map() });

export const bodyOf = (chunk: Chunk | undefined): string[] => (chunk ? chunk.lines.map(safe) : []);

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

export const riskyIndexes = (ctx: Pick<ChunkCtx, "chunks" | "risks">): number[] => ctx.chunks.flatMap((c, i) => (riskOf(c, ctx.risks) ? [i] : []));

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

function withNote(state: ChunkUi, text: string): ChunkUi {
  const notes = new Map(state.notes);

  if (text) {
    notes.set(state.at, text);
  } else {
    notes.delete(state.at);
  }

  return { ...state, mode: ChunkMode.Review, input: "", notes };
}

function stepNoteMode(state: ChunkUi, key: string): ChunkStep {
  const note = stepNote(state.input, key);

  if (note.step === NoteStep.Cancel) {
    return { state: { ...state, mode: ChunkMode.Review, input: "" }, action: ChunkAction.None };
  }

  if (note.step === NoteStep.Submit) {
    return { state: withNote(state, note.text.trim()), action: ChunkAction.None };
  }

  return { state: { ...state, input: note.text }, action: ChunkAction.None };
}

export function stepChunks(state: ChunkUi, input: ViewerInput, ctx: ChunkCtx): ChunkStep {
  const none = (s: ChunkUi): ChunkStep => ({ state: s, action: ChunkAction.None });

  if (input.kind === "click") {
    return none(state);
  }

  if (input.kind === "wheel") {
    return state.mode === ChunkMode.Note ? none(state) : none(scroll(state, ctx, input.lines));
  }

  if (state.mode === ChunkMode.Note) {
    return stepNoteMode(state, input.key);
  }

  switch (input.key) {
    case "]":
      return none(goTo(state, ctx, state.at + 1));
    case "[":
      return none(goTo(state, ctx, state.at - 1));
    case "}":
      return jumpRisky(state, ctx, Direction.Forward);
    case "{":
      return jumpRisky(state, ctx, Direction.Backward);
    case "j":
    case "down":
      return none(scroll(state, ctx, 1));
    case "k":
    case "up":
      return none(scroll(state, ctx, -1));
    case "pgdn":
    case " ":
      return none(scroll(state, ctx, ctx.height - 1));
    case "pgup":
      return none(scroll(state, ctx, -(ctx.height - 1)));
    case "home":
    case "g":
      return none(goTo(state, ctx, 0));
    case "end":
    case "G":
      return none(goTo(state, ctx, ctx.chunks.length - 1));
    case "c":
      return ctx.chunks[state.at] ? none({ ...state, mode: ChunkMode.Note, input: state.notes.get(state.at) ?? "" }) : none(state);
    case "s":
      return state.notes.size ? { state, action: ChunkAction.Send } : { state, action: ChunkAction.None, notice: "no notes to send: c adds one to this chunk" };
    case "y":
      return state.notes.size ? { state, action: ChunkAction.None, notice: `${state.notes.size} unsent note${state.notes.size === 1 ? "" : "s"}: s sends them, or clear each with c and an empty line` } : { state, action: ChunkAction.Approve };
    case "r":
      return { state, action: ChunkAction.Reload };
    case "q":
    case "escape":
    case "ctrl-c":
      return { state, action: ChunkAction.Back };
    default:
      return none(state);
  }
}

export interface ChunkHead {
  ws: string;
  summary: string;
}

function headerRows(state: ChunkUi, ctx: ChunkCtx, head: ChunkHead): string[] {
  const chunk = ctx.chunks[state.at];
  const risky = riskyIndexes(ctx).length;
  const counts = [`chunk ${ctx.chunks.length ? state.at + 1 : 0} of ${ctx.chunks.length}`, `${risky} risky`, `${state.notes.size} note${state.notes.size === 1 ? "" : "s"}`].join(" · ");
  const rows = [`${bold(`local review · ${safe(head.ws)}`)}${dim(` · ${counts} · ${safe(head.summary)}`)}`];

  if (!chunk) {
    return rows;
  }

  rows.push(chunk.kind === ChunkKind.Error ? colorize(safe(chunk.header), "red") : `${bold(safe(`${chunk.repo}/${chunk.file}`))} ${chunk.kind === ChunkKind.Hunk ? colorize(safe(chunk.header), "cyan") : dim(safe(chunk.header))}`);
  const risk = riskOf(chunk, ctx.risks);

  if (risk) {
    rows.push(colorize(`⚠ risk: ${safe(risk.why)}`, "yellow"));
  }

  const note = state.notes.get(state.at);

  if (note) {
    rows.push(colorize(`✎ note: ${safe(note)}`, "purple"));
  }

  return rows;
}

export const EMPTY_REVIEW = "no committed changes against the branch base";

export function chunkScreen(state: ChunkUi, ctx: Omit<ChunkCtx, "height">, head: ChunkHead, size: { rows: number; cols: number }, notice = ""): string[] {
  const head0 = headerRows(state, { ...ctx, height: 0 }, head);
  const height = Math.max(1, size.rows - head0.length - 1);
  const chunk = ctx.chunks[state.at];
  const body = chunk ? bodyOf(chunk).map(colorDiffLine) : [dim(EMPTY_REVIEW)];
  const foot = state.mode === ChunkMode.Note ? `note> ${state.input}█   Enter keeps it (empty clears), Esc cancels` : notice || CHUNK_FOOTER;
  const footer = notice && state.mode !== ChunkMode.Note ? bold(foot) : dim(foot);

  return [...head0, ...Array.from({ length: height }, (_, i) => body[state.top + i] ?? ""), footer].map((l) => clipAnsi(l, size.cols));
}

export const chunkBodyHeight = (state: ChunkUi, ctx: Omit<ChunkCtx, "height">, head: ChunkHead, rows: number): number => Math.max(1, rows - headerRows(state, { ...ctx, height: 0 }, head).length - 1);
