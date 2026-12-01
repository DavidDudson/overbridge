import { type Artifact, ArtifactKind } from "./artifacts";
import { bold, cell, colorize, dim, inverse, stripControl, type Color } from "./term";
import { clipAnsi, type ViewerInput } from "./diff-viewer";

/** Words of `text` wrapped to `width` columns; a word longer than the width is broken over rows. */
export function wrapText(text: string, width: number): string[] {
  const w = Math.max(8, width);
  const out: string[] = [];
  let line = "";

  for (const word of text.split(/\s+/).filter(Boolean)) {
    // a word longer than a row (a URL, a path) is broken over rows rather than cut
    for (let rest = word; rest; rest = rest.slice(w)) {
      const piece = rest.slice(0, w);

      if (line && line.length + 1 + piece.length > w) {
        out.push(line);
        line = piece;
      } else {
        line = line ? `${line} ${piece}` : piece;
      }
    }
  }

  return line ? [...out, line] : out.length ? out : [""];
}

/** Markdown as styled screen lines: headings bold, bullets and quotes wrapped with a hanging indent, code blocks and tables kept as they are. */
export function renderMarkdown(text: string, width: number): string[] {
  const out: string[] = [];
  let fenced = false;

  // artifact text comes from files and diffs anyone may have written: no escape sequence reaches the terminal
  for (const raw of text.replace(/\r/g, "").replaceAll("\t", "    ").split("\n")) {
    const line = stripControl(raw).replace(/\s+$/, "");

    if (line.trim().startsWith("```")) {
      fenced = !fenced;
      out.push(dim(line));
      continue;
    }

    if (fenced || line.startsWith("|") || line.startsWith("    ")) {
      out.push(fenced ? dim(line) : line);
      continue;
    }

    const heading = /^(#{1,6})\s+(.*)$/.exec(line);

    if (heading) {
      out.push("", ...wrapText(heading[2]!, width).map((l) => (heading[1]!.length <= 2 ? colorize(bold(l), "cyan") : bold(l))));
      continue;
    }

    const item = /^(\s*)([-*]|\d+[.)])\s+(.*)$/.exec(line);

    if (item) {
      const lead = `${item[1]}${/\d/.test(item[2]!) ? item[2] : "•"} `;
      const rows = wrapText(item[3]!, width - lead.length);
      out.push(...rows.map((l, i) => (i === 0 ? lead : " ".repeat(lead.length)) + l));
      continue;
    }

    if (line.startsWith(">")) {
      out.push(...wrapText(line.replace(/^>\s?/, ""), width - 2).map((l) => dim(`▎ ${l}`)));
      continue;
    }

    out.push(...(line.trim() ? wrapText(line, width) : [""]));
  }

  return out;
}

const KIND_COLOR: Record<ArtifactKind, Color> = {
  [ArtifactKind.Plan]: "blue",
  [ArtifactKind.TestPlan]: "cyan",
  [ArtifactKind.Handoff]: "purple",
  [ArtifactKind.Review]: "yellow",
  [ArtifactKind.PrBody]: "green",
  [ArtifactKind.Check]: "grey",
  [ArtifactKind.Scratch]: "grey",
};

/** `3m`, `2h`, `5d` since `at`. */
export function ago(at: number, now: number): string {
  const s = Math.max(0, Math.floor((now - at) / 1000));

  if (s < 60) return `${s}s`;

  if (s < 3600) return `${Math.floor(s / 60)}m`;

  if (s < 86400) return `${Math.floor(s / 3600)}h`;

  return `${Math.floor(s / 86400)}d`;
}

/** One list row: age, kind, then the title (with the workspace first when `withWs`). */
export function listRow(a: Artifact, width: number, now: number, withWs: boolean, selected: boolean): string {
  const kind = colorize(cell(a.kind, 9), KIND_COLOR[a.kind]);
  const text = `${cell(ago(a.at, now), 3)} ${kind} ${withWs ? `${a.ws} · ` : ""}${a.title}`;
  const row = clipAnsi(text, width);

  return selected ? inverse(row.replace(/\x1b\[0m/g, "\x1b[0m\x1b[7m")) : row;
}

export interface ViewState {
  sel: number;
  /** First line of the document in the window. */
  top: number;
  /** Whether the list spans every workspace. */
  all: boolean;
}

export interface ViewCtx {
  count: number;
  docLines: number;
  height: number;
}

export type ViewAction = "quit" | "reload" | "scope" | "none";

export interface ViewStepResult {
  state: ViewState;
  action: ViewAction;
}

/** One input applied to the viewer: `j/k` and the wheel scroll the document, `n/p` (or `J/K`, tab) pick another artifact, `w` flips the scope, `r` reloads. Pure. */
export function viewStep(state: ViewState, input: ViewerInput, ctx: ViewCtx): ViewStepResult {
  const maxTop = Math.max(0, ctx.docLines - ctx.height);
  const scroll = (to: number): ViewStepResult => ({ state: { ...state, top: Math.max(0, Math.min(maxTop, to)) }, action: "none" });
  const pick = (to: number): ViewStepResult => ({ state: { ...state, sel: Math.max(0, Math.min(Math.max(0, ctx.count - 1), to)), top: 0 }, action: "none" });

  if (input.kind === "wheel") return scroll(state.top + input.lines);

  if (input.kind === "click") return { state, action: "none" };

  switch (input.key) {
    case "q":
    case "ctrl-c":
    case "escape":
      return { state, action: "quit" };
    case "j":
    case "down":
      return scroll(state.top + 1);
    case "k":
    case "up":
      return scroll(state.top - 1);
    case " ":
    case "pgdn":
      return scroll(state.top + ctx.height - 1);
    case "b":
    case "pgup":
      return scroll(state.top - ctx.height + 1);
    case "halfdown":
      return scroll(state.top + Math.floor(ctx.height / 2));
    case "halfup":
      return scroll(state.top - Math.floor(ctx.height / 2));
    case "g":
    case "home":
      return scroll(0);
    case "G":
    case "end":
      return scroll(maxTop);
    case "n":
    case "J":
    case "tab":
      return pick(state.sel + 1);
    case "p":
    case "K":
      return pick(state.sel - 1);
    case "w":
      return { state: { ...state, all: !state.all, sel: 0, top: 0 }, action: "scope" };
    case "r":
      return { state, action: "reload" };
    default:
      return { state, action: "none" };
  }
}

export const VIEW_LEGEND = "j/k scroll  space/b page  n/p artifact  w this ws/all  r refresh  q close";
