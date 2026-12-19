// Records tests/golden/text.json from src/term.ts: run it from the repo root with `bun run crates/ob-termtext/tests/record.ts`.
import { writeFileSync } from "node:fs";
import { bold, cell, COLORS, colorize, dim, fit, fitTail, flatLine, inverse, isColor, isUnsafeCode, plural, stripControl, textWidth, type Color } from "../../../src/term";

const TEXTS = ["", "a", "abc", "hello world", "⏳ wait", "✅ done ✅", "🚀 launch", "a\u{fe0f}b", "👨\u{200d}👩 family", "\u{e0b0} glyph \u{f0001}", "…already", "tab\there", "x".repeat(40), "⚪⚫❌❓⌛", "😀😀😀😀"];
const WIDTHS = [0, 1, 2, 3, 4, 5, 8, 12, 20, 50];
const widths = TEXTS.map((text) => ({ text, out: textWidth(text) }));
const fits = TEXTS.flatMap((text) => WIDTHS.map((width) => ({ text, width, fit: fit(text, width), tail: fitTail(text, width), cell: cell(text, width) })));
const stripTexts = ["plain", "a\u{1b}[31mred\u{1b}[0m", "line\nbreak\r\n", "del\u{7f}x", "c1\u{85}\u{9f}y", "tab\tkept?", "\u{200e}bidi\u{202e}", "\u{2028}sep", "\u{61c}\u{200f}\u{2029}\u{202a}\u{202b}\u{202c}\u{202d}\u{2065}\u{2066}\u{2069}\u{206a}\u{202f}\u{a0}\u{7e}"];
const strips = stripTexts.map((text) => ({ text, strip: stripControl(text), flat: flatLine(text), unsafe: [...text].map((ch) => isUnsafeCode(ch.codePointAt(0) ?? 0)) }));
const flats = ["  padded  ", "a\n\nb", "x\u{1b}[0m y", "\n", "", "one\ttwo", "\u{85}x", "\u{feff}x\u{feff}", "\u{a0}x\u{3000}", "\u{1680}y\u{2003}"].map((text) => ({ text, flat: flatLine(text) }));
const colors = Object.keys(COLORS).map((name) => ({ name, is: isColor(name), code: COLORS[name as Color], painted: colorize("hi", name as Color) }));
const styles = { inverse: inverse("s"), dim: dim("s"), bold: bold("s"), notColor: isColor("pink") };
const plurals = [0, 1, 2, 11].map((count) => ({ count, out: plural(count, "check") }));

writeFileSync(new URL("./golden/text.json", import.meta.url), `${JSON.stringify({ widths, fits, strips, flats, colors, styles, plurals })}\n`);
