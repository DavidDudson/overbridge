/** What a raw terminal sends: keys, wheel notches and mouse reports, and text cut to columns with only colour kept. */
import { isUnsafeCode, textWidth } from "./term";

const ESC = "\x1b";
const RESET = `${ESC}[0m`;

/** Colour and weight only: no conceal, reverse or blink, so a file cannot hide or fake diff content. */
const SGR = "\\x1b\\[(?:(?:0|1|2|3|4|22|23|24|27|3[0-79]|4[0-79]|9[0-7]|10[0-7]|[34]8;5;\\d{1,3}|[34]8;2;\\d{1,3};\\d{1,3};\\d{1,3})(?:;|(?=m)))*m";
const unsafe = (ch: string): boolean => isUnsafeCode(ch.codePointAt(0)!);

/** `s` cut to `width` visible columns, colour sequences kept whole and not counted; a colour set before the cut is reset. Everything else unsafe is dropped. */
export function clipAnsi(text: string, width: number): string {
  const colour = new RegExp(SGR, "uy");
  let out = "";
  let used = 0;
  let index = 0;

  while (index < text.length) {
    if (text[index] === ESC) {
      colour.lastIndex = index;

      const end = colour.exec(text);

      out += end ? end[0] : "";
      index += end ? end[0].length : 1;
      continue;
    }

    const ch = String.fromCodePoint(text.codePointAt(index)!);

    if (unsafe(ch)) {
      index += ch.length;
      continue;
    }

    const charWidth = textWidth(ch);

    if (used + charWidth > width) break;

    out += ch;
    used += charWidth;
    index += ch.length;
  }

  return `${out}${RESET}`;
}

export type ViewerInput =
  | { kind: "key"; key: string }
  | { kind: "wheel"; lines: number }
  | { kind: "click"; col: number; row: number }
  | { kind: "drag"; col: number; row: number }
  | { kind: "release"; col: number; row: number };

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
const WHEEL_LINES = 3;

/** One SGR mouse report as an input: a wheel notch or a left button event; undefined for any other button. */
function decodeMouse(mouse: RegExpExecArray): ViewerInput | undefined {
  const button = Number(mouse[1]);

  if (button === 64 || button === 65) return { kind: "wheel", lines: button === 64 ? -WHEEL_LINES : WHEEL_LINES };
  const at = { col: Number(mouse[2]) - 1, row: Number(mouse[3]) - 1 };
  const left = (button & ~(4 | 8 | 16 | 32)) === 0;

  if (left && mouse[4] === "m") return { kind: "release", ...at };

  if (left && (button & 32) !== 0) return { kind: "drag", ...at };

  return left ? { kind: "click", ...at } : undefined;
}

/** Reads a chunk from a raw terminal with SGR mouse reporting on: keys, wheel notches and left clicks. */
export function decodeViewerInput(data: string): ViewerInput[] {
  const out: ViewerInput[] = [];
  let rest = data;

  while (rest) {
    const mouse = MOUSE.exec(rest);

    if (mouse) {
      const input = decodeMouse(mouse);

      if (input) out.push(input);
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
      if (rest.length === 1) out.push({ kind: "key", key: "escape" });
      rest = rest.slice(CSI.exec(rest)?.[0].length ?? 1);
      continue;
    }

    const ch = String.fromCodePoint(rest.codePointAt(0)!);
    out.push({ kind: "key", key: KEYS.get(ch) ?? ch });
    rest = rest.slice(ch.length);
  }

  return out;
}
