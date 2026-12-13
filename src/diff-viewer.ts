/**
 * The diff viewer, pure parts. As an overlay: a file list in the left quarter and, beside it, one scrolling side-by-side
 * diff of every file. As the tab's diff column (`ViewerLayout.Inline`): the same diff alone, one column, no list. The list only jumps: choosing a file moves the diff to where that file starts. Layout, key handling and
 * the summary view live here so they are unit-tested; `diff-viewer-data.ts` reads git and `diff-viewer-run.ts` owns the tty.
 */
import { type DiffView, headerLine, type Numstat } from "./diff-view";
import type { SideRow } from "./focused-diff";
import { dim, fit, inverse, stripControl, textWidth } from "./term";
import { paintSegs, type Seg, wordSegments, type WordPair } from "./word-diff";

const ESC = "\x1b";
const RESET = `${ESC}[0m`;
const RED = `${ESC}[31m`;
const GREEN = `${ESC}[32m`;
const BOLD = `${ESC}[1m`;

export interface ViewerFile {
  /** What the list shows: the path, prefixed with the repo when the workspace has several. */
  label: string;
  status: "modified" | "added" | "deleted" | "renamed";
  added: number;
  removed: number;
  /** Set when the focused mode hides the file: the kind of noise, or `noise` for several. */
  noise?: string;
}

/** The list takes a quarter of the width, at least this many columns. */
export const LIST_MIN_COLUMNS = 14;

export interface Widths {
  list: number;
  right: number;
}

/** How the viewer lays out: the file list beside a side-by-side diff (the overlay), or the diff alone, one column, inline (the tab's diff column). */
export const ViewerLayout = { Split: "split", Inline: "inline" } as const;

export type ViewerLayout = (typeof ViewerLayout)[keyof typeof ViewerLayout];

/** Columns of the list and of the diff beside it; one column between them holds the divider. The inline layout has no list. */
export function widths(columns: number, layout: ViewerLayout = ViewerLayout.Split): Widths {
  if (layout === ViewerLayout.Inline) {
    return { list: 0, right: Math.max(1, columns) };
  }

  const list = Math.min(Math.max(LIST_MIN_COLUMNS, Math.floor(columns * 0.25)), Math.max(1, columns - 2));

  return { list, right: Math.max(1, columns - list - 1) };
}

/** Colour and weight only: no conceal, reverse or blink, so a file cannot hide or fake diff content. */
const SGR = "\\x1b\\[(?:(?:0|1|2|3|4|22|23|24|27|3[0-79]|4[0-79]|9[0-7]|10[0-7]|[34]8;5;\\d{1,3}|[34]8;2;\\d{1,3};\\d{1,3};\\d{1,3})(?:;|(?=m)))*m";

/** Control characters (C0 but tab and newline, DEL, C1) and bidi or line-separator characters that reorder or break a line. */
// eslint-disable-next-line no-control-regex -- the control characters are what is being removed
const UNSAFE = /[\x00-\x08\x0b-\x1f\x7f-\x9f\u061c\u200e\u200f\u2028\u2029\u202a-\u202e\u2066-\u2069]/;

/**
 * Text that came from a changed file or a tool, made safe to write to the terminal: the colour sequences above stay, and
 * every other escape or control character goes (a file can carry OSC 52 clipboard writes, title changes, cursor movement).
 * A dropped escape leaves its parameters behind as inert, visible text, so nothing after it is lost.
 */
export function sgrOnly(text: string): string {
  return text.replace(new RegExp(`(${SGR})|${UNSAFE.source}`, "gu"), (_m, colour: string | undefined) => colour ?? "");
}

/** `s` cut to `width` visible columns, colour sequences kept whole and not counted; a colour set before the cut is reset. Everything else unsafe is dropped. */
export function clipAnsi(s: string, width: number): string {
  const colour = new RegExp(SGR, "uy");
  let out = "";
  let used = 0;
  let i = 0;

  while (i < s.length) {
    if (s[i] === ESC) {
      colour.lastIndex = i;

      const end = colour.exec(s);

      out += end ? end[0] : "";
      i += end ? end[0].length : 1;
      continue;
    }

    const ch = String.fromCodePoint(s.codePointAt(i)!);

    if (UNSAFE.test(ch)) {
      i += ch.length;
      continue;
    }

    const w = textWidth(ch);

    if (used + w > width) break;

    out += ch;
    used += w;
    i += ch.length;
  }

  return `${out}${RESET}`;
}

/** `text` cut to `width` columns keeping its end, which is the part of a path that tells files apart. */
function tailFit(text: string, width: number): string {
  if (textWidth(text) <= width) return fit(text, width);
  const chars = [...text];
  let out = "";

  for (let i = chars.length - 1; i >= 0 && textWidth(`…${chars[i]}${out}`) <= width; i--) out = `${chars[i]}${out}`;

  return fit(`…${out}`, width);
}

const STATUS_LETTER = { modified: "M", added: "A", deleted: "D", renamed: "R" } as const;

/** One list row, `width` columns: the name (its end, when it does not fit) and the counts, the chosen file inverted. */
export function listRow(file: ViewerFile, selected: boolean, width: number): string {
  const counts = `+${file.added} −${file.removed}`;
  const name = tailFit(`${STATUS_LETTER[file.status]} ${file.label}`, Math.max(1, width - textWidth(counts) - 2));
  const plain = fit(` ${name} ${counts}`, width);

  if (selected) return inverse(plain);

  if (file.noise) return dim(plain);

  return ` ${name} ${GREEN}+${file.added}${RESET} ${RED}−${file.removed}${RESET}${" ".repeat(Math.max(0, width - textWidth(plain)))}`;
}

/** The first list row to show so the chosen file stays in a window of `height` rows, moving as little as it can. */
export function listTopFor(sel: number, top: number, height: number, count: number): number {
  const max = Math.max(0, count - height);

  if (sel < top) return Math.min(sel, max);

  if (sel >= top + height) return Math.min(sel - height + 1, max);

  return Math.min(top, max);
}

/** `text` in `color`, tabs expanded, fitted to `width` columns. */
const colourCell = (text: string, width: number, color: string) => `${color}${fit(text.replaceAll("\t", "  "), width)}${color ? RESET : ""}`;

/** The words a removed line and the added line beside it share and change; undefined for any other row or two lines too unlike to be one edit. */
function wordsOf(row: Exclude<SideRow, { note: string }>): WordPair | undefined {
  if (!row.left?.removed || !row.right?.added) return undefined;

  const plain = (text: string) => stripControl(text.replaceAll("\t", "  "));

  return wordSegments(plain(row.left.text), plain(row.right.text));
}

/** `segs` painted in `color` after `sign`, fitted to `width` columns: a cut ends in an ellipsis. */
function segCell(sign: string, segs: readonly Seg[], width: number, color: string): string {
  const used = textWidth(sign) + textWidth(segs.map((s) => s.text).join(""));
  const head = sign ? `${color}${sign}${RESET}` : "";

  if (used <= width) return `${head}${paintSegs(segs, color)}${" ".repeat(width - used)}`;

  return `${clipAnsi(`${head}${paintSegs(segs, color)}`, Math.max(0, width - 1))}${color}…${RESET}`;
}

/** Side-by-side rows laid out in `width` columns: the old line on the left, red when removed, the new one on the right, green when added. */
export function pairRows(rows: readonly SideRow[], width: number): string[] {
  const half = Math.max(1, Math.floor((width - 3) / 2));
  const cell = (text: string, color: string) => colourCell(text, half, color);

  return rows.map((row) => {
    if ("note" in row) return dim(fit(row.note, width));

    const words = wordsOf(row);
    const left = words ? segCell("", words.old, half, RED) : row.left ? cell(row.left.text, row.left.removed ? RED : "") : " ".repeat(half);
    const right = words ? segCell("", words.new, half, GREEN) : row.right ? cell(row.right.text, row.right.added ? GREEN : "") : " ".repeat(half);

    return `${left}${dim(" │ ")}${right}`;
  });
}

/**
 * The same rows as `pairRows`, one column wide: context once, and each run of changes as its removed lines in red, then
 * its added lines in green, so a narrow pane never splits the diff in two.
 */
export function inlineRows(rows: readonly SideRow[], width: number): string[] {
  const line = (sign: string, text: string, color: string) => colourCell(`${sign}${text}`, width, color);
  const isChange = (row: SideRow) => !("note" in row) && (row.left?.removed === true || row.right?.added === true);

  return rows.flatMap((row, i) => {
    if ("note" in row) {
      return [dim(fit(row.note, width))];
    }

    if (!isChange(row)) {
      const text = row.right?.text ?? row.left?.text ?? "";

      return [line(" ", text, "")];
    }

    if (i > 0 && isChange(rows[i - 1]!)) {
      return [];
    }

    const after = rows.slice(i + 1).findIndex((r) => !isChange(r));
    const run = rows.slice(i, after < 0 ? rows.length : i + 1 + after).filter((r): r is Exclude<SideRow, { note: string }> => !("note" in r));

    const removed = run.flatMap((r) => {
      const words = wordsOf(r);

      return r.left ? [words ? segCell("-", words.old, width, RED) : line("-", r.left.text, r.left.removed ? RED : "")] : [];
    });

    const added = run.flatMap((r) => {
      const words = wordsOf(r);

      return r.right ? [words ? segCell("+", words.new, width, GREEN) : line("+", r.right.text, r.right.added ? GREEN : "")] : [];
    });

    return [...removed, ...added];
  });
}

/** The file whose section holds line `line`; `starts` is each file's first line, ascending. */
export function fileAt(starts: readonly number[], line: number): number {
  let at = 0;

  starts.forEach((start, i) => {
    if (start <= line) at = i;
  });

  return at;
}

export const clampTop = (top: number, total: number, height: number) => Math.max(0, Math.min(top, total - height));

const STATUS_COLOR = { modified: "", added: GREEN, deleted: RED, renamed: "" } as const;

/**
 * The summary view: the totals under the header, one row per file with its change counts and why the focused mode hides
 * it (if it does), then the focused counts (`stats`, the lines of `renderStats`).
 */
export function summaryLines(files: readonly ViewerFile[], view: DiffView, stats: readonly string[]): string[] {
  const total: Numstat = files.reduce((n, f) => ({ files: n.files + 1, added: n.added + f.added, deleted: n.deleted + f.removed }), { files: 0, added: 0, deleted: 0 });
  const out = [headerLine(view, total), ""];
  const nameWidth = Math.min(60, Math.max(4, ...files.map((f) => textWidth(f.label))));

  for (const f of files) {
    const counts = `${GREEN}+${f.added}${RESET} ${RED}−${f.removed}${RESET}`;
    const why = f.noise ? dim(`  hidden when focused: ${f.noise}`) : "";

    out.push(` ${STATUS_COLOR[f.status]}${STATUS_LETTER[f.status]}${RESET}  ${tailFit(f.label, nameWidth)}  ${counts}${why}`);
  }

  if (stats.length) out.push("", `${BOLD}focused view${RESET}`, ...stats.map((l) => `  ${l}`));

  if (!files.length) out.push(dim(" no changes"));

  return out;
}

export type ViewerInput =
  | { kind: "key"; key: string }
  | { kind: "wheel"; lines: number }
  | { kind: "click"; col: number; row: number }
  | { kind: "drag"; col: number; row: number }
  | { kind: "release"; col: number; row: number };

/** A mouse selection in screen cells; `from` is where the button went down, `to` where it is now. */
export interface Selection {
  from: { col: number; row: number };
  to: { col: number; row: number };
}

/** The columns of screen row `row` that `sel` covers, as a half-open range of cells; undefined when the row is outside it. */
export function selectedCols(sel: Selection | undefined, row: number): [number, number] | undefined {
  if (!sel) return undefined;

  const [a, b] = sel.from.row < sel.to.row || (sel.from.row === sel.to.row && sel.from.col <= sel.to.col) ? [sel.from, sel.to] : [sel.to, sel.from];

  if (row < a.row || row > b.row) return undefined;

  return [row === a.row ? a.col : 0, row === b.row ? b.col + 1 : Infinity];
}

/** Walks `s` cell by cell, calling `each(piece, isChar, col, width)` for every colour sequence (`isChar` false, width 0) and every printable character (its first column and width). */
function walkCells(s: string, each: (piece: string, isChar: boolean, col: number, width: number) => void): void {
  const colour = new RegExp(SGR, "uy");
  let col = 0;
  /** Where the last printable character began: a zero-width one (a joiner, a variation selector) belongs to it. */
  let last = 0;
  let i = 0;

  while (i < s.length) {
    if (s[i] === ESC) {
      colour.lastIndex = i;

      const end = colour.exec(s);

      if (end) each(end[0], false, col, 0);

      i += end ? end[0].length : 1;
      continue;
    }

    const ch = String.fromCodePoint(s.codePointAt(i)!);
    const w = textWidth(ch);

    if (!UNSAFE.test(ch)) each(ch, true, w > 0 ? col : last, w);

    if (w > 0) last = col;

    col += w;
    i += ch.length;
  }
}

/** `s` with the cells in `[from, to)` inverted. */
export function paintSelection(s: string, from: number, to: number): string {
  let out = "";

  walkCells(s, (piece, isChar, col) => {
    out += isChar && col >= from && col < to ? `${ESC}[7m${piece}${ESC}[27m` : piece;
  });

  return out;
}

/** The plain text of the cells in `[from, to)` of `s`, without its colours and trailing blanks. */
export function plainCols(s: string, from: number, to: number): string {
  let out = "";

  walkCells(s, (piece, isChar, col) => {
    if (isChar && col >= from && col < to) out += piece;
  });

  return out.trimEnd();
}

/** `cols` moved left by `offset` screen columns (the list column), so it indexes the right column's own text. */
export function shiftCols(cols: readonly [number, number], offset: number): [number, number] {
  return [Math.max(0, cols[0] - offset), cols[1] - offset];
}

/** The plain text under `sel`: each row's covered cells of the right column (`rows`, by screen row), rows joined by newlines. */
export function selectedText(rows: readonly string[], sel: Selection, offset: number): string {
  const lines: string[] = [];

  for (let y = Math.min(sel.from.row, sel.to.row); y <= Math.max(sel.from.row, sel.to.row); y++) {
    const cols = selectedCols(sel, y);

    if (cols) lines.push(plainCols(rows[y] ?? "", ...shiftCols(cols, offset)));
  }

  return lines.join("\n").trimEnd();
}

const KEYS = new Map<string, string>([
  [`${ESC}[A`, "up"],
  [`${ESC}OA`, "up"],
  [`${ESC}[B`, "down"],
  [`${ESC}OB`, "down"],
  [`${ESC}[5~`, "pgup"],
  [`${ESC}[6~`, "pgdn"],
  [`${ESC}[H`, "home"],
  [`${ESC}[F`, "end"],
  [`${ESC}[1~`, "home"],
  [`${ESC}[4~`, "end"],
  ["\r", "enter"],
  ["\n", "enter"],
  ["\x03", "ctrl-c"],
  ["\x06", "pgdn"],
  ["\x02", "pgup"],
  ["\x04", "halfdown"],
  ["\x15", "halfup"],
]);

const MOUSE = /^\x1b\[<(\d+);(\d+);(\d+)([Mm])/;
const CSI = /^\x1b\[[0-9;?]*[ -/]*[@-~]/;

/** Lines one wheel notch scrolls. */
export const WHEEL_LINES = 3;

/** Reads a chunk from a raw terminal with SGR mouse reporting on: keys, wheel notches and left clicks. */
export function decodeViewerInput(data: string): ViewerInput[] {
  const out: ViewerInput[] = [];
  let rest = data;

  while (rest) {
    const mouse = MOUSE.exec(rest);

    if (mouse) {
      const button = Number(mouse[1]);

      if (button === 64 || button === 65) out.push({ kind: "wheel", lines: button === 64 ? -WHEEL_LINES : WHEEL_LINES });
      else {
        const at = { col: Number(mouse[2]) - 1, row: Number(mouse[3]) - 1 };
        const left = (button & ~(4 | 8 | 16 | 32)) === 0;

        if (left && mouse[4] === "m") out.push({ kind: "release", ...at });
        else if (left && (button & 32) !== 0) out.push({ kind: "drag", ...at });
        else if (left) out.push({ kind: "click", ...at });
      }

      rest = rest.slice(mouse[0].length);
      continue;
    }

    const named = [...KEYS.keys()].find((seq) => seq.length > 1 && rest.startsWith(seq));

    if (named) {
      out.push({ kind: "key", key: KEYS.get(named)! });
      rest = rest.slice(named.length);
      continue;
    }

    if (rest.startsWith(ESC)) {
      if (rest.length === 1) {
        out.push({ kind: "key", key: "escape" });
        rest = "";
      } else {
        rest = rest.slice(CSI.exec(rest)?.[0].length ?? 1);
      }

      continue;
    }

    const ch = String.fromCodePoint(rest.codePointAt(0)!);
    out.push({ kind: "key", key: KEYS.get(ch) ?? ch });
    rest = rest.slice(ch.length);
  }

  return out;
}

export interface ViewerState {
  /** The chosen file in the list. */
  sel: number;
  /** First line of the diff (or of the summary) in the window. */
  top: number;
  /** First file row in the list window. */
  listTop: number;
  summary: boolean;
}

/** What a key asks of the loop beyond moving: close, flip a switch, or read git again. */
export type ViewerAction = "quit" | "mode" | "scope" | "context" | "refresh" | "older" | "newer";

export interface ViewerContext {
  /** First line of each file in the diff. */
  starts: readonly number[];
  /** Lines in the diff, and in the summary. */
  docLines: number;
  summaryLines: number;
  /** Rows of the body: the list and the diff each show this many. */
  height: number;
  /** Columns of the list, where a click chooses a file. */
  listWidth: number;
}

export interface StepResult {
  state: ViewerState;
  action?: ViewerAction;
}

/** Moves the diff to where file `sel` starts and leaves the summary. */
export function jump(state: ViewerState, ctx: ViewerContext, sel: number): ViewerState {
  const at = Math.max(0, Math.min(sel, ctx.starts.length - 1));

  return {
    sel: at,
    top: clampTop(ctx.starts[at] ?? 0, ctx.docLines, ctx.height),
    listTop: listTopFor(at, state.listTop, ctx.height, ctx.starts.length),
    summary: false,
  };
}

/** The state after one input, and the action it asks for. */
export function step(state: ViewerState, input: ViewerInput, ctx: ViewerContext): StepResult {
  const total = state.summary ? ctx.summaryLines : ctx.docLines;

  /** Scrolling moves the diff, and the list's choice follows to the file in view. */
  const scrollTo = (top: number): StepResult => {
    const next = clampTop(top, total, ctx.height);
    const sel = state.summary ? state.sel : fileAt(ctx.starts, next);

    return { state: { ...state, top: next, sel, listTop: listTopFor(sel, state.listTop, ctx.height, ctx.starts.length) } };
  };

  if (input.kind === "wheel") return scrollTo(state.top + input.lines);

  if (input.kind === "drag" || input.kind === "release") return { state };

  if (input.kind === "click") {
    const index = state.listTop + input.row - 1;

    if (input.col < ctx.listWidth && input.row >= 1 && index < ctx.starts.length) return { state: jump(state, ctx, index) };

    return { state };
  }

  switch (input.key) {
    case "q":
    case "escape":
    case "ctrl-c":
      return { state, action: "quit" };
    case "v":
      return { state, action: "mode" };
    case "t":
      return { state, action: "scope" };
    case "c":
      return { state, action: "context" };
    case "r":
      return { state, action: "refresh" };
    case "[":
      return { state, action: "older" };
    case "]":
      return { state, action: "newer" };
    case "s":
      return { state: state.summary ? jump(state, ctx, state.sel) : { ...state, summary: true, top: 0 } };
    case "up":
    case "p":
      return { state: jump(state, ctx, state.sel - 1) };
    case "down":
    case "n":
      return { state: jump(state, ctx, state.sel + 1) };
    case "enter":
      return { state: jump(state, ctx, state.sel) };
    case "j":
      return scrollTo(state.top + 1);
    case "k":
      return scrollTo(state.top - 1);
    case "pgdn":
    case " ":
      return scrollTo(state.top + Math.max(1, ctx.height - 1));
    case "pgup":
    case "b":
      return scrollTo(state.top - Math.max(1, ctx.height - 1));
    case "halfdown":
      return scrollTo(state.top + Math.max(1, Math.floor(ctx.height / 2)));
    case "halfup":
      return scrollTo(state.top - Math.max(1, Math.floor(ctx.height / 2)));
    case "g":
    case "home":
      return scrollTo(0);
    case "G":
    case "end":
      return scrollTo(total);
    default:
      return { state };
  }
}

/** The keys the footer lists. */
export const footer = (view: DiffView, summary: boolean, pane = false) =>
  ` ↑↓ file  j/k wheel scroll  v ${view.mode === "focused" ? "full" : "focused"}  s ${summary ? "diff" : "summary"}  c ${view.relaxed ? "tight" : "relaxed"}  t ${view.scope === "turn" ? "branch" : "turn"}  [ ] recent  r refresh  q ${pane ? "refresh" : "close"}`;
