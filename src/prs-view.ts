import { alternate } from "./anim";
import { Action, Keyset, legendOf } from "./keys";
import { ACTION_KEY, actionsOf, mergeability, needsMe, WATCH_KEY, nextOf, sectionsOf, Stage, STAGE_LOOK, stageOf } from "./pr-stage";
import { age, CHROME, type PrRow, scrollLines, type ViewState } from "./pr-rows";
import { silencedTitle } from "./silence";
import { REVIEWER_LOOK, type ReviewerStatus } from "./reviewers";
import { WatchMark } from "./watch";
import { doingOf, watchActivity, type WsCell, wsText } from "./pr-workspace";
import { bold, boxBottom, boxRow, boxTop, cell, colorize, dim, fit, inverse, textWidth } from "./term";
import { ICON } from "./icons";
import { ownRow, prsIn, stackPrefix, withLayers, withoutLayers } from "./pr-stacks";
import { fieldCells, fieldColumns, fieldHeader, paintedTail, plainCell, titleCell } from "./decor-lists";

/** How one PR list draws itself. `order` is the rows in cursor order, which is how the pane indexes them. */
export interface PrView {
  order(rows: readonly PrRow[]): readonly PrRow[];
  /** The scroll offset that keeps row `selected` on screen, when the view draws lines that are not rows (section headers). */
  scroll?(rows: readonly PrRow[], selected: number, offset: number, body: number): number;
  render(rows: readonly PrRow[], ui: ViewState): string[];
  /** Whether anything on screen moves, so the pane redraws on a short tick. */
  animated(rows: readonly PrRow[]): boolean;
  /** Rows the frame uses besides the PR rows; `CHROME` when unset. */
  chrome?: number;
  /** Screen lines the rows take, section headers included. */
  lineCount(rows: readonly PrRow[]): number;
}

/** The Pull Requests frame has a detail line above the footer for the selected PR's watch and workspace. */
export const PRS_CHROME = CHROME + 1;

const NEXT_WIDTH = 20;
const MERGE_WIDTH = 8;
const WS_WIDTH = 12;

/** The repo to age columns and their gaps, and the least title width a row keeps before the extra columns give way. */
const BEFORE_WIDTH = 42;
const MIN_TITLE = 12;

const EMPTY = "no open PRs of yours";
const LEGEND = legendOf(Keyset.prs, { [Action.Enter]: "", [Action.Expand]: "stack", [Action.NextTable]: "" });

const isConflict = (r: PrRow) => r.mergeable === "CONFLICTING";

/** One screen line of the list: a section header, or the PR at `row` of the ordered rows. */
type Line = { header: Stage; count: number } | { row: number };

/** Each stage's rows, a stack placed by its summary and followed by its expanded layers. */
const sectionsWithLayers = (rows: readonly PrRow[]) => sectionsOf(withoutLayers(rows)).map((s) => ({ stage: s.stage, rows: withLayers(s.rows, rows) }));

/** The ordered rows as screen lines: a header before each stage's rows, counting every PR a folded stack holds. */
export function linesOf(rows: readonly PrRow[]): Line[] {
  const out: Line[] = [];
  let i = 0;

  for (const s of sectionsWithLayers(rows)) {
    out.push({ header: s.stage, count: prsIn(s.rows) });

    for (let n = 0; n < s.rows.length; n++) out.push({ row: i++ });
  }

  return out;
}

/** Cursor order: rows grouped by stage, each keeping the order the search gave, a stack's layers under its bottom PR. */
const order = (rows: readonly PrRow[]): readonly PrRow[] => sectionsWithLayers(rows).flatMap((s) => s.rows);

/** The line offset that keeps the selected row, and its section header when it is the first, in the `body` lines. */
const scroll = (rows: readonly PrRow[], selected: number, offset: number, body: number): number => scrollLines(linesOf(rows), selected, offset, body);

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

  if (mark === WatchMark.Stuck) return ICON.Alert;

  return "";
}

/** The watch keys a row offers: wake and pause on a watched PR, resume on a paused one. */
function watchLegend(mark: WatchMark | undefined): string[] {
  if (mark === WatchMark.Watching || mark === WatchMark.Stuck) return [`${WATCH_KEY.wake} wake`, `${WATCH_KEY.toggle} pause watch`];

  if (mark === WatchMark.Paused) return [`${WATCH_KEY.wake} wake`, `${WATCH_KEY.toggle} resume watch`];

  return [];
}

/** The footer legend: the keys that act on the selected row first, then the movement keys. */
export function legendFor(row: PrRow | undefined, mark?: WatchMark, bound = ""): string {
  const keys = row && !row.merged ? [...actionsOf(row).map((a) => `${ACTION_KEY[a].key} ${ACTION_KEY[a].word}`), ...watchLegend(mark)] : [];

  return [...keys, LEGEND, ...(bound ? [bound] : [])].join("   ");
}

function checkedLabel(checkedAt: number | undefined, now: number): string {
  if (checkedAt === undefined) return "";

  if (now - checkedAt < 60_000) return "checked just now";

  return `checked ${age(new Date(checkedAt).toISOString(), now)} ago`;
}

/** The bottom border's watch part: how many PRs are watched and when the watch tick last ran. */
export function watchSummary(watch: ViewState["watch"], now: number, workspaces?: ViewState["workspaces"]): string[] {
  const watching = [...(watch?.marks.values() ?? [])].filter((m) => m !== WatchMark.Paused).length;
  const checked = checkedLabel(watch?.checkedAt, now);
  const doing = watchActivity([...(watch?.entries ?? [])].map(([url, entry]) => ({ entry, cell: workspaces?.get(url) })));

  if (!watching && !checked) return [];

  return [[`${ICON.Watching} ${watching}`, checked].filter(Boolean).join(" "), ...(doing ? [doing] : [])];
}

const ago = (iso: string, now: number) => {
  const a = age(iso, now);

  return a === "" || a === "0m" ? "just now" : `${a} ago`;
};

/** The detail line for the selected PR: what the watch did with it and what its workspace is doing. Empty when neither holds it. */
export function detailLine(row: PrRow | undefined, watch: ViewState["watch"], cell: WsCell | undefined, now: number): string {
  if (!row || row.merged) return "";
  const entry = watch?.entries?.get(row.url);
  const parts: string[] = [];

  if (entry) {
    if (entry.paused) parts.push(`watch paused ${ago(entry.paused, now)}`);
    else if (entry.failure) parts.push(`watch: delivery failed${entry.failedAt ? ` ${ago(entry.failedAt, now)}` : ""}: ${entry.failure}`);
    else if (entry.firedAt) parts.push(`watch: ${doingOf(entry.firedFor)} (${entry.firedFor ?? "trigger"}) since ${ago(entry.firedAt, now)}`);
    else parts.push(`watching since ${ago(entry.since, now)}, nothing fired yet`);
  }

  if (cell) {
    const state = cell.asleep ? "removed, recreated on a trigger" : cell.iceboxed ? "iceboxed" : `${cell.digit !== undefined ? `#${cell.digit} ` : ""}${cell.state ?? "no agent state"}`;

    parts.push(`workspace ${cell.ws}: ${state}`);
  }

  return parts.join(" · ");
}

/** The Pull Requests panel as screen rows: PRs in sections by stage, each with what to do next. Pure, so it is snapshot-tested. */
function render(rows: readonly PrRow[], { selected, offset, height, width, message, now, silenced = new Set(), watch, workspaces, bound = "", decor }: ViewState): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - PRS_CHROME);
  const markOf = (r: PrRow | undefined) => (r ? watch?.marks.get(r.url) : undefined);
  // a narrow pane drops the workspace column first, then the merge one, so a row never runs past the frame
  const room = inner - BEFORE_WIDTH - NEXT_WIDTH - 2 - MIN_TITLE;
  const showMerge = room >= MERGE_WIDTH + 1;
  const showWs = showMerge && room >= MERGE_WIDTH + WS_WIDTH + 2;
  // a decorator's columns take what the title can spare beyond MIN_TITLE, after the pane's own columns
  const fields = fieldColumns(decor, inner - BEFORE_WIDTH - NEXT_WIDTH - 2 - (showMerge ? MERGE_WIDTH + 1 : 0) - (showWs ? WS_WIDTH + 1 : 0), MIN_TITLE);
  const head = `${cell("repo", 20)} ${cell("#", 5)} ${cell("", 2)} ${cell("cop", 3)} ${cell("rab", 3)} ${cell("age", 4)} ${showMerge ? `${cell("merge", MERGE_WIDTH)} ` : ""}${showWs ? `${cell("workspace", WS_WIDTH)} ` : ""}${cell("next", NEXT_WIDTH)} ${fieldHeader(fields)}title`;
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
    const merge = mergeability(r);
    const mergeCell = cell(merge.label, MERGE_WIDTH);
    const wsCell = showWs ? `${cell(fit(wsText(workspaces?.get(r.url)), WS_WIDTH), WS_WIDTH)} ` : "";

    // widths are measured on plain text, so the colour goes on after each cell is fitted
    const before = [cell(r.repo.slice(0, 20), 20), cell(String(r.number), 5), cell(watchIcon(markOf(r)), 2), cell(botIcon(r.bots, "Copilot"), 3), cell(botIcon(r.bots, "CodeRabbit"), 3), cell(age(r.updatedAt, now), 4)].join(" ");
    const extra = decor?.rows.get(r.url);
    const cells = fieldCells(fields, extra);
    const titleWidth = Math.max(0, inner - textWidth(before) - NEXT_WIDTH - 2 - (showMerge ? MERGE_WIDTH + 1 : 0) - (showWs ? WS_WIDTH + 1 : 0) - textWidth(cells));
    const titled = titleCell(silencedTitle(`${stackPrefix(r)}${r.title}`, silenced.has(r.url)), extra?.badges ?? [], titleWidth);
    const draw = (nextText: string, mergeText = mergeCell, title = titled.title) => `${before} ${showMerge ? `${mergeText} ` : ""}${wsCell}${nextText} ${cells}${title}`;

    // the next step is coloured when it is mine to take; a selected or quiet row is drawn as one piece, its badges with it
    if (isSelected) out.push(boxRow(inverse(draw(nextCell, mergeCell, plainCell(titled)))));
    else if (quiet) out.push(boxRow(dim(draw(nextCell, mergeCell, plainCell(titled)))));
    else out.push(boxRow(`${draw(needsMe(r) ? bold(colorize(nextCell, STAGE_LOOK[stageOf(r)].color)) : dim(nextCell), colorize(mergeCell, merge.ok ? "green" : merge.label === "conflict" ? "red" : "grey"))}${titled.badges.length ? paintedTail(titled) : ""}`));
  }

  for (let i = visible.length; i < body; i++) out.push(boxRow(rows.length === 0 && i === 0 ? dim(fit(EMPTY, inner)) : fit("", inner)));
  const detail = detailLine(rows[selected], watch, workspaces?.get(rows[selected]?.url ?? ""), now);

  out.push(boxRow(detail ? fit(detail, inner) : fit("", inner)));
  out.push(boxRow(message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(legendFor(rows[selected] && ownRow(rows[selected]), markOf(rows[selected]), bound), inner))));
  const open = rows.filter((r) => !r.merged);
  const conflicts = open.filter(isConflict).length;
  const mine = open.filter(needsMe).length;
  const parts = [`${prsIn(open)} open`, ...(mine > 0 ? [`${mine} need you`] : []), ...(conflicts > 0 ? [`${conflicts} conflicting`] : []), ...watchSummary(watch, now, workspaces)];

  out.push(boxBottom(width, parts.join(" · "), conflicts > 0 ? "red" : "yellow"));

  return out;
}

export const prsView: PrView = { order, scroll, render, chrome: PRS_CHROME, lineCount: (rows) => linesOf(rows).length, animated: (rows) => rows.some(isConflict) };
