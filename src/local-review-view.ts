import { Action, Keyset, legendOf } from "./keys";
import type { LocalReviewRow } from "./local-review";
import { age } from "./pr-rows";
import { bold, boxBottom, boxRow, boxTop, cell, colorize, dim, fit, inverse, stripControl } from "./term";

const EMPTY = "nothing awaits local review; a workspace lands here once its agent marks the work ready";
export const LOCAL_REVIEW_LABELS = { [Action.Enter]: "review chunk by chunk", [Action.Freeze]: "thaw", [Action.Delete]: "drop from this list" };

const LEGEND = legendOf(Keyset.localReview, LOCAL_REVIEW_LABELS);

export const LOCAL_REVIEW_CHROME = 4;

const WS_COLUMNS = 24;
const AGE_COLUMNS = 4;
const STATE_COLUMNS = 7;

export interface LocalReviewView {
  selected: number;
  offset: number;
  height: number;
  width: number;
  message: string;
  now: number;
}

export function renderLocalReview(rows: readonly LocalReviewRow[], { selected, offset, height, width, message, now }: LocalReviewView): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - LOCAL_REVIEW_CHROME);
  const head = `${cell("workspace", WS_COLUMNS)} ${cell("age", AGE_COLUMNS)} ${cell("state", STATE_COLUMNS)} summary`;
  const visible = rows.slice(offset, offset + body);

  const lines = visible.map((r, i) => {
    const text = fit(`${cell(r.ws.slice(0, WS_COLUMNS), WS_COLUMNS)} ${cell(age(r.since, now), AGE_COLUMNS)} ${cell(r.iceboxed ? "iced" : "open", STATE_COLUMNS)} ${stripControl(r.summary) || r.claims.join("  ")}`, inner);

    return boxRow(offset + i === selected ? inverse(text) : text);
  });

  const padding = Array.from({ length: body - visible.length }, (_, i) => boxRow(rows.length === 0 && i === 0 ? dim(fit(EMPTY, inner)) : fit("", inner)));
  const footer = message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(LEGEND, inner));

  return [boxTop("Local review", width), boxRow(dim(fit(head, inner))), ...lines, ...padding, boxRow(footer), boxBottom(width, `${rows.length} awaiting`, rows.length ? "purple" : "blue")];
}
