/** Terminal helpers shared by the interactive panes: sizing, styling, drawing and input decoding. */

const ESC = "\x1b";

export const ENTER_SCREEN = `${ESC}[?1049h${ESC}[?25l${ESC}[?1000h${ESC}[?1002h${ESC}[?1006h`;
export const LEAVE_SCREEN = `${ESC}[?1002l${ESC}[?1000l${ESC}[?1006l${ESC}[?25h${ESC}[?1049l`;

/** Starts a frame that replaces the whole screen: colours reset, no autowrap (a full last column must not eat the clear), every cell blank. */
export const FRAME_START = `${ESC}[0m${ESC}[?7l${ESC}[2J`;

/** Ends it: autowrap back on. */
export const FRAME_END = `${ESC}[?7h`;

/** The OSC 52 sequence that puts `text` on the system clipboard (tmux forwards it with `set-clipboard on`). */
export const copySequence = (text: string): string => `${ESC}]52;c;${Buffer.from(text, "utf8").toString("base64")}\x07`;

export const inverse = (s: string) => `${ESC}[7m${s}${ESC}[0m`;
export const dim = (s: string) => `${ESC}[2m${s}${ESC}[0m`;
export const bold = (s: string) => `${ESC}[1m${s}${ESC}[0m`;

export const COLORS = { red: "31", green: "32", yellow: "33", blue: "34", purple: "35", cyan: "36", grey: "38;5;245" } as const;

export type Color = keyof typeof COLORS;

/** Whether `name` is one of the colours. */
export const isColor = (name: string): name is Color => Object.hasOwn(COLORS, name);

/** `s` padded with spaces to `width` columns by display width, so emoji cells line up. */
export const cell = (s: string, width: number): string => s + " ".repeat(Math.max(0, width - textWidth(s)));

/** `s` without control characters, so API text cannot move the cursor or spoof a row on the tty. */
export const stripControl = (s: string): string => [...s].filter((c) => !isControlCode(c.codePointAt(0)!)).join("");

/** Whether a code point is a C0 or C1 control character or DEL. */
const isControlCode = (code: number): boolean => code <= 0x1f || (code >= 0x7f && code <= 0x9f);

const BIDI_AND_SEPARATORS = new Set([0x61c, 0x200e, 0x200f, 0x2028, 0x2029]);

/** Whether a code point is a control character other than tab and newline, or a bidi or line-separator character that reorders or breaks a line. */
export const isUnsafeCode = (code: number): boolean =>
  (isControlCode(code) && code !== 0x09 && code !== 0x0a) ||
  BIDI_AND_SEPARATORS.has(code) ||
  (code >= 0x202a && code <= 0x202e) ||
  (code >= 0x2066 && code <= 0x2069);

export const colorize = (s: string, color: Color) => `${ESC}[${COLORS[color]}m${s}${ESC}[0m`;

/** Emoji below U+1F000 that terminals draw two columns wide. Every other emoji the panes use is astral. */
const WIDE_BMP = new Set([0x231b, 0x23f3, 0x2705, 0x2753, 0x274c, 0x26aa, 0x26ab]);

/** Private use code points: Nerd Font glyphs, one column wide in a Nerd Font Mono. */
const isPrivateUse = (cp: number) => (cp >= 0xe000 && cp <= 0xf8ff) || cp >= 0xf0000;

/** Columns one code point takes: 2 for emoji, 0 for variation selectors and joiners, else 1. */
const cpWidth = (cp: number) => (cp === 0xfe0f || cp === 0x200d ? 0 : isPrivateUse(cp) ? 1 : cp >= 0x1f000 || WIDE_BMP.has(cp) ? 2 : 1);

/** Terminal columns `text` takes (no escape sequences). */
export const textWidth = (text: string): number => [...text].reduce((n, ch) => n + cpWidth(ch.codePointAt(0)!), 0);

/** `text` cut or padded to exactly `width` columns; a cut ends in an ellipsis. */
export function fit(text: string, width: number): string {
  if (width <= 0) return "";
  const full = textWidth(text);

  if (full <= width) return text + " ".repeat(width - full);
  let out = "";
  let used = 0;

  for (const ch of text) {
    const w = cpWidth(ch.codePointAt(0)!);

    if (used + w > width - 1) break;
    out += ch;
    used += w;
  }

  return `${out}…${" ".repeat(width - 1 - used)}`;
}

/** `text` in `width` columns, keeping its end visible: a cut starts with an ellipsis, so a prompt's cursor stays on screen. */
export function fitTail(text: string, width: number): string {
  if (textWidth(text) <= width) {
    return fit(text, width);
  }

  const tail = [...text].reduceRight((kept, ch) => (textWidth(ch + kept) <= width - 1 ? ch + kept : kept), "");

  return fit(`…${tail}`, width);
}

/** Colour and weight sequences, the only escapes a styled row carries. */
const SGR_SEQ = /\x1b\[[0-9;]*m/g;

/**
 * `row` padded with blanks to `width` columns, so it overwrites everything an earlier, longer row left on its line.
 * The pad follows a colour reset, so a style left open at the end of the row does not tint it. A full row is unchanged.
 */
function padRow(row: string, width: number): string {
  const short = width - textWidth(row.replace(SGR_SEQ, ""));

  if (short <= 0) return row;

  return `${row}${row.includes(ESC) ? `${ESC}[0m` : ""}${" ".repeat(short)}`;
}

/**
 * Draw `rows` (styled, at most `width` columns each) top-down in a `height`-row screen.
 * Every row is padded to the full width and rows past the end are blanked, so a shorter row or a shrinking list
 * leaves nothing of the previous frame behind (the painter rewrites only changed rows and never clears a line itself).
 */
export function frame(rows: string[], height: number, width: number): string {
  let out = "";

  for (let y = 0; y < height; y++) out += `${ESC}[${y + 1};1H${padRow(rows[y] ?? "", width)}`;

  return out;
}

export type Input =
  | { kind: "key"; key: string }
  /** Left-button press at a 0-based cell. */
  | { kind: "click"; col: number; row: number };

const NAMED = new Map<string, string>([
  [`${ESC}[A`, "up"],
  [`${ESC}[B`, "down"],
  [`${ESC}[C`, "right"],
  [`${ESC}[D`, "left"],
  [`${ESC}[Z`, "shift-tab"],
  [`${ESC}OA`, "up"],
  [`${ESC}OB`, "down"],
  ["\r", "enter"],
  ["\n", "enter"],
  ["\t", "tab"],
  ["\x03", "ctrl-c"],
  [ESC, "escape"],
]);

const MOUSE = /^\x1b\[<(\d+);(\d+);(\d+)([Mm])/;
const CSI = /^\x1b\[[0-9;?]*[ -/]*[@-~]/;

/**
 * Decode a chunk read from a raw terminal with SGR mouse reporting on. Wheel turns and
 * mouse movement are dropped; unknown escape sequences are skipped whole.
 */
export function decodeInput(data: string): Input[] {
  const out: Input[] = [];
  let rest = data;

  while (rest) {
    const mouse = MOUSE.exec(rest);

    if (mouse) {
      const button = Number(mouse[1]);

      // plain left press: no wheel (64), motion (32) or other-button bits
      if (mouse[4] === "M" && (button & ~(4 | 8 | 16)) === 0) out.push({ kind: "click", col: Number(mouse[2]) - 1, row: Number(mouse[3]) - 1 });
      rest = rest.slice(mouse[0].length);
      continue;
    }

    const named = [...NAMED.keys()].find((seq) => seq.length > 1 && rest.startsWith(seq));

    if (named) {
      out.push({ kind: "key", key: NAMED.get(named)! });
      rest = rest.slice(named.length);
      continue;
    }

    if (rest.startsWith(ESC) && rest.length > 1) {
      rest = rest.slice(CSI.exec(rest)?.[0].length ?? 1);
      continue;
    }

    const ch = String.fromCodePoint(rest.codePointAt(0)!);
    out.push({ kind: "key", key: NAMED.get(ch) ?? ch });
    rest = rest.slice(ch.length);
  }

  return out;
}

/** Box-drawing for a rounded, dim frame around a pane. `width` is the full pane width. */
const edge = (s: string) => colorize(s, "grey");

export const boxTop = (title: string, width: number) => {
  const label = title ? ` ${fit(title, Math.max(1, width - 6)).trimEnd()} ` : "";

  return `${edge("╭─")}${bold(label)}${edge(`${"─".repeat(Math.max(0, width - 3 - textWidth(label)))}╮`)}`;
};

export const boxDivider = (width: number) => edge(`├${"─".repeat(Math.max(0, width - 2))}┤`);

/** The bottom border, with an optional `label` set into it in `color` (yellow, for a message, by default). */
export const boxBottom = (width: number, label = "", color: Color = "yellow") => {
  if (!label) return edge(`╰${"─".repeat(Math.max(0, width - 2))}╯`);
  const text = ` ${fit(label, Math.max(1, width - 6)).trimEnd()} `;

  return `${edge("╰─")}${colorize(text, color)}${edge(`${"─".repeat(Math.max(0, width - 3 - textWidth(text)))}╯`)}`;
};

/** One cell of the left or right border. */
export const boxSide = () => edge("│");

/** A row of content (already styled, fitted to `width - 4`) between the side borders with one column of padding. */
export const boxRow = (content: string) => `${edge("│")} ${content} ${edge("│")}`;

/** `text` as one line: a control character (newline, carriage return, escape) would submit early or drive the TUI, so each run becomes a space. */
export const flatLine = (text: string): string => text.replace(/[\x00-\x1f\x7f]+/g, " ").trim();

export const plural = (n: number, noun: string): string => `${n} ${noun}${n === 1 ? "" : "s"}`;
