import { alternate } from "./anim";
import { Action, Keyset, legendOf } from "./keys";
import { ACTION_KEY, actionsOf, needsMe, WATCH_KEY, nextOf, sectionsOf, Stage, STAGE_LOOK, stageOf } from "./pr-stage";
import { age, CHROME, type PrRow, type ViewState } from "./pr-rows";
import { silencedTitle } from "./silence";
import { REVIEWER_LOOK, type ReviewerStatus } from "./reviewers";
import { WatchMark } from "./watch";
import { bold, boxBottom, boxRow, boxTop, cell, colorize, dim, fit, inverse, textWidth } from "./term";
import { ICON } from "./icons";

/** How one PR list draws itself. `order` is the rows in cursor order, which is how the pane indexes them. */
export interface PrView {
  order(rows: readonly PrRow[]): readonly PrRow[];
  /** The scroll offset that keeps row `selected` on screen, when the view draws lines that are not rows (section headers). */
  scroll?(rows: readonly PrRow[], selected: number, offset: number, body: number): number;
  render(rows: readonly PrRow[], ui: ViewState): string[];
  /** Whether anything on screen moves, so the pane redraws on a short tick. */
  animated(rows: readonly PrRow[]): boolean;
}

const NEXT_WIDTH = 20;

const EMPTY = "no open PRs of yours";
const LEGEND = legendOf(Keyset.prs, { [Action.Enter]: "" });

const isConflict = (r: PrRow) => r.mergeable === "CONFLICTING";

/** One screen line of the list: a section header, or the PR at `row` of the ordered rows. */
type Line = { header: Stage; count: number } | { row: number };

/** The ordered rows as screen lines: a header before each stage's rows. */
export function linesOf(rows: readonly PrRow[]): Line[] {
  const out: Line[] = [];
  let i = 0;

  for (const s of sectionsOf(rows)) {
    out.push({ header: s.stage, count: s.rows.length });

    for (let n = 0; n < s.rows.length; n++) out.push({ row: i++ });
  }

  return out;
}

/** Cursor order: rows grouped by stage, each keeping the order the search gave. */
const order = (rows: readonly PrRow[]): readonly PrRow[] => sectionsOf(rows).flatMap((s) => s.rows);

/** The line offset that keeps the selected row, and its section header when it is the first, in the `body` lines. */
const scroll = (rows: readonly PrRow[], selected: number, offset: number, body: number): number => scrollLines(linesOf(rows), selected, offset, body);

/** The offset into `lines` (section headers and rows) that keeps row `selected`, and its header when it leads a section, in `body` lines. */
export function scrollLines(lines: readonly ({ header: unknown } | { row: number })[], selected: number, offset: number, body: number): number {
  const at = lines.findIndex((l) => "row" in l && l.row === selected);

  if (at < 0) return 0;
  const first = lines[at - 1] && "header" in lines[at - 1]!;
  const top = first ? at - 1 : at;
  let next = offset;

  if (top < next) next = top;

  if (at >= next + body) next = at - body + 1;

  return Math.max(0, Math.min(next, Math.max(0, lines.length - body)));
}

/** Review decision as one glyph: approved, changes requested, review still required, or nothing required. */
export function decisionIcon(decision: string | undefined): string {
  if (decision === "APPROVED") return ICON.Done;

  if (decision === "CHANGES_REQUESTED") return ICON.Alert;

  if (decision === "REVIEW_REQUIRED") return ICON.Pending;

  return "·";
}

/** One bot's glyph, or `·` when the repo does not use it. */
export function botIcon(bots: readonly ReviewerStatus[] | undefined, name: ReviewerStatus["name"]): string {
  const b = bots?.find((x) => x.name === name);

  return b ? REVIEWER_LOOK[b.state].icon : "·";
}

/** A watched row's glyph: an eye while triggers fire, a sleep sign while paused. */
export function watchIcon(mark: WatchMark | undefined): string {
  if (mark === WatchMark.Watching) return ICON.Watching;

  if (mark === WatchMark.Paused) return ICON.Idle;

  return "";
}

/** The watch keys a row offers: wake and pause on a watched PR, resume on a paused one. */
function watchLegend(mark: WatchMark | undefined): string[] {
  if (mark === WatchMark.Watching) return [`${WATCH_KEY.wake} wake`, `${WATCH_KEY.toggle} pause watch`];

  if (mark === WatchMark.Paused) return [`${WATCH_KEY.wake} wake`, `${WATCH_KEY.toggle} resume watch`];

  return [];
}

/** The footer legend: the keys that act on the selected row first, then the movement keys. */
export function legendFor(row: PrRow | undefined, mark?: WatchMark): string {
  const keys = row && !row.merged ? [...actionsOf(row).map((a) => `${ACTION_KEY[a].key} ${ACTION_KEY[a].word}`), ...watchLegend(mark)] : [];

  return [...keys, LEGEND].join("   ");
}

function checkedLabel(checkedAt: number | undefined, now: number): string {
  if (checkedAt === undefined) return "";

  if (now - checkedAt < 60_000) return "checked just now";

  return `checked ${age(new Date(checkedAt).toISOString(), now)} ago`;
}

/** The bottom border's watch part: how many PRs are watched and when the watch tick last ran. */
export function watchSummary(watch: ViewState["watch"], now: number): string[] {
  const watching = [...(watch?.marks.values() ?? [])].filter((m) => m === WatchMark.Watching).length;
  const checked = checkedLabel(watch?.checkedAt, now);

  if (!watching && !checked) return [];

  return [[`${ICON.Watching} ${watching}`, checked].filter(Boolean).join(" ")];
}

/** The Pull Requests panel as screen rows: PRs in sections by stage, each with what to do next. Pure, so it is snapshot-tested. */
function render(rows: readonly PrRow[], { selected, offset, height, width, message, now, silenced = new Set(), watch }: ViewState): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - CHROME);
  const markOf = (r: PrRow | undefined) => (r ? watch?.marks.get(r.url) : undefined);
  const head = `${cell("repo", 20)} ${cell("#", 5)} ${cell("", 2)} ${cell("cop", 3)} ${cell("rab", 3)} ${cell("age", 4)} ${cell("next", NEXT_WIDTH)} title`;
  const out: string[] = [boxTop("Pull Requests", width), boxRow(dim(fit(head, inner)))];
  const visible = linesOf(rows).slice(offset, offset + body);

  for (const line of visible) {
    if ("header" in line) {
      const look = STAGE_LOOK[line.header];
      const icon = line.header === Stage.Conflict ? alternate(look.icon, look.alt ?? look.icon, now) : look.icon;
      const text = fit(`${icon} ${look.title} (${line.count})`, inner);

      out.push(boxRow(line.header === Stage.Merged ? dim(text) : bold(colorize(text, look.color))));
      continue;
    }

    const r = rows[line.row]!;
    const isSelected = line.row === selected;
    const quiet = r.draft || r.merged === true || silenced.has(r.url);
    const nextCell = cell(nextOf(r), NEXT_WIDTH);

    // widths are measured on plain text, so the colour goes on after each cell is fitted
    const before = [cell(r.repo.slice(0, 20), 20), cell(String(r.number), 5), cell(watchIcon(markOf(r)), 2), cell(botIcon(r.bots, "Copilot"), 3), cell(botIcon(r.bots, "CodeRabbit"), 3), cell(age(r.updatedAt, now), 4)].join(" ");
    const titleWidth = Math.max(0, inner - textWidth(before) - NEXT_WIDTH - 2);
    const title = fit(silencedTitle(r.title, silenced.has(r.url)), titleWidth);
    const draw = (nextText: string) => `${before} ${nextText} ${title}`;

    // the next step is coloured when it is mine to take; a selected or quiet row is drawn as one piece
    if (isSelected) out.push(boxRow(inverse(draw(nextCell))));
    else if (quiet) out.push(boxRow(dim(draw(nextCell))));
    else out.push(boxRow(draw(needsMe(r) ? bold(colorize(nextCell, STAGE_LOOK[stageOf(r)].color)) : dim(nextCell))));
  }

  for (let i = visible.length; i < body; i++) out.push(boxRow(rows.length === 0 && i === 0 ? dim(fit(EMPTY, inner)) : fit("", inner)));
  out.push(boxRow(message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(legendFor(rows[selected], markOf(rows[selected])), inner))));
  const open = rows.filter((r) => !r.merged);
  const conflicts = open.filter(isConflict).length;
  const mine = open.filter(needsMe).length;
  const parts = [`${open.length} open`, ...(mine > 0 ? [`${mine} need you`] : []), ...(conflicts > 0 ? [`${conflicts} conflicting`] : []), ...watchSummary(watch, now)];

  out.push(boxBottom(width, parts.join(" · "), conflicts > 0 ? "red" : "yellow"));

  return out;
}

export const prsView: PrView = { order, scroll, render, animated: (rows) => rows.some(isConflict) };
