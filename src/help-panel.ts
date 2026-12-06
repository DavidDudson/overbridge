import { bold, boxDivider, boxRow, fit, type Input, textWidth } from "./term";
import { HELP_KEY } from "./sidebar-keys";
import type { HelpGroup } from "./help-keys";

/**
 * The sidebar's hotkey help panel, pure: the lines of the groups for a width, how many rows the panel takes, its scroll,
 * and the rows to draw. The sidebar owns the open flag and the offset.
 */

/** What the bottom border shows to say the panel exists; a click on it opens the panel. */
export const HELP_HINT = "? keys";

/** Under this many inner columns, each key takes its own line. */
export const NARROW_INNER = 40;

/** A panel is at most a third of the pane (its height divided by this), but never fewer rows than `MIN_PANEL_ROWS`. */
const PANEL_HEIGHT_DIVISOR = 3;
export const MIN_PANEL_ROWS = 4;

/** Rows a panel spends on its divider and title before any content. */
const PANEL_CHROME = 2;

const GAP = "  ";

/** One listed key as a line fragment. */
const entryText = (key: string, word: string) => `${key} ${word}`;

/**
 * The panel's content lines, each at most `inner` columns: a header per group, then its keys. Wide, keys of a group
 * flow along a line separated by two spaces; narrow, one key per line.
 */
export function helpLines(groups: readonly HelpGroup[], inner: number): string[] {
  const lines: string[] = [];
  const narrow = inner < NARROW_INNER;

  for (const group of groups) {
    if (group.entries.length === 0) continue;
    lines.push(bold(fit(group.title, inner)));
    let line = "";

    for (const { key, word } of group.entries) {
      const text = entryText(key, word);

      if (narrow) {
        lines.push(fit(`  ${text}`, inner));
      } else if (!line) {
        line = text;
      } else if (textWidth(line) + textWidth(GAP) + textWidth(text) <= inner) {
        line += GAP + text;
      } else {
        lines.push(fit(line, inner));
        line = text;
      }
    }

    if (line) lines.push(fit(line, inner));
  }

  return lines;
}

/** Rows the whole panel takes in a pane `height` rows tall holding `lineCount` content lines; none when it is closed. */
export function panelRows(open: boolean, height: number, lineCount: number): number {
  if (!open) return 0;
  const cap = Math.max(MIN_PANEL_ROWS, Math.floor(height / PANEL_HEIGHT_DIVISOR));

  return Math.min(lineCount + PANEL_CHROME, cap);
}

/** `offset` moved by `delta` lines and kept inside the content for a panel of `rows` rows. */
export function scrollHelp(offset: number, delta: number, lineCount: number, rows: number): number {
  const visible = Math.max(0, rows - PANEL_CHROME);

  return Math.max(0, Math.min(offset + delta, lineCount - visible));
}

/** The panel's rows (`rows` of them): a divider, a title that says how to scroll and close, then the content from `offset`. */
export function renderHelp(lines: readonly string[], offset: number, rows: number, width: number): string[] {
  if (rows <= 0) return [];
  const inner = Math.max(0, width - 4);
  const visible = Math.max(0, rows - PANEL_CHROME);
  const at = scrollHelp(offset, 0, lines.length, rows);
  const more = lines.length > visible ? " · j/k scroll" : "";
  const body = lines.slice(at, at + visible).map((l) => boxRow(fit(l, inner)));
  const pad = Array.from({ length: Math.max(0, visible - body.length) }, () => boxRow(" ".repeat(inner)));

  return [boxDivider(width), boxRow(bold(fit(`Hotkeys${more} · ? close`, inner))), ...body, ...pad].slice(0, rows);
}

/** The hint starts after the border's corner and dash (`╰─`); a space pads it on each side. */
const HINT_START_COL = 2;
const HINT_PAD = 2;

/** Whether a click at `col`,`row` lands on the hint in the bottom border of a pane `height` rows tall. */
export function hitsHelpHint(col: number, row: number, height: number): boolean {
  return row === height - 1 && col >= HINT_START_COL && col < HINT_START_COL + HELP_HINT.length + HINT_PAD;
}

/** What one input does to the help panel. `pass` leaves it to the rest of the sidebar's keys. */
export type HelpStep = { kind: "toggle" } | { kind: "close" } | { kind: "scroll"; delta: 1 | -1 } | { kind: "pass" };

/** `?` or a click on the hint toggles; while open, Esc closes and j/k/up/down scroll; anything else passes. */
export function helpKeyStep(open: boolean, input: Input, height: number): HelpStep {
  if (input.kind === "click") return hitsHelpHint(input.col, input.row, height) ? { kind: "toggle" } : { kind: "pass" };

  if (input.key === HELP_KEY) return { kind: "toggle" };

  if (!open) return { kind: "pass" };

  if (input.key === "escape") return { kind: "close" };

  if (input.key === "j" || input.key === "down") return { kind: "scroll", delta: 1 };

  if (input.key === "k" || input.key === "up") return { kind: "scroll", delta: -1 };

  return { kind: "pass" };
}

/** The bottom border's label: the hint, then the version when there is one. */
export const borderLabel = (version: string): string => (version ? `${HELP_HINT} · ${version}` : HELP_HINT);
