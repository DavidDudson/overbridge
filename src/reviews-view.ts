import { alternate, spinner } from "./anim";
import { age, CHROME, type PrRow, scrollLines, type ViewState } from "./pr-rows";
import { silencedTitle } from "./silence";
import { ciLook, conflictLook, HEALTH_LOOK } from "./pr-look";
import type { PrView } from "./prs-view";
import { Action, Keyset, legendOf } from "./keys";
import { SORT_LABEL, type SortMode } from "./sort-mode";
import { REVIEWER_LOOK, type ReviewerStatus } from "./reviewers";
import { bold, boxBottom, boxRow, boxTop, type Color, colorize, dim, fit, inverse } from "./term";
import { ICON } from "./icons";
import { prCount, stackPrefix, topsOf, withLayers } from "./pr-stacks";

/** How the reviews are ordered until the user cycles it: what needs doing first. */
export const DEFAULT_REVIEWS_SORT: SortMode = "status";

export type Group = "direct" | "team";

const GROUPS: Record<Group, { title: string; unit: string }> = {
  direct: { title: "Asked of me", unit: "direct" },
  team: { title: "Asked of my teams", unit: "via teams" },
};

const groupOf = (r: PrRow): Group => r.group ?? "direct";

/** The rows split into the two tables, each keeping the order of `rows`; an expanded stack's layers stay under its bottom PR's group. */
export const split = (rows: readonly PrRow[]): Record<Group, PrRow[]> => {
  const tops = topsOf(rows);

  return { direct: withLayers(tops.filter((r) => groupOf(r) === "direct"), rows), team: withLayers(tops.filter((r) => groupOf(r) === "team"), rows) };
};

/** PRs in `rows`, a folded stack counting all its layers. */
const prsIn = (rows: readonly PrRow[]): number => rows.reduce((n, r) => n + prCount(r), 0);

/** Cursor order: the direct table, then the team table. */
const order = (rows: readonly PrRow[]): readonly PrRow[] => {
  const { direct, team } = split(rows);

  return [...direct, ...team];
};

type Key = "merge" | "repo" | "num" | "ci" | "copilot" | "rabbit" | "env" | "via" | "author" | "age";

interface Column {
  key: Key;
  title: string;
  width: number;
  /** When the title would be too narrow, columns with a drop order go, lowest first. */
  drop?: number;
}

/** Both tables use these, so every column lines up from one table to the next. */
const COLUMNS: readonly Column[] = [
  { key: "merge", title: "merge", width: 11 },
  { key: "repo", title: "repo", width: 18 },
  { key: "num", title: "#", width: 5 },
  { key: "ci", title: "ci", width: 3 },
  { key: "copilot", title: "copilot", width: 7 },
  { key: "rabbit", title: "rabbit", width: 7 },
  { key: "env", title: "review", width: 8, drop: 4 },
  { key: "via", title: "asked via", width: 14, drop: 2 },
  { key: "author", title: "author", width: 10, drop: 1 },
  { key: "age", title: "age", width: 4, drop: 3 },
];

const MIN_TITLE = 16;

/** The columns that fit in `inner` columns while leaving the title `MIN_TITLE`. */
export function columnsFor(inner: number): Column[] {
  const used = (cols: Column[]) => cols.reduce((n, c) => n + c.width + 1, 0);
  let cols = [...COLUMNS];

  while (inner - used(cols) < MIN_TITLE) {
    const next = cols.filter((c) => c.drop !== undefined).toSorted((a, b) => a.drop! - b.drop!)[0];

    if (!next) break;
    cols = cols.filter((c) => c !== next);
  }

  return cols;
}

interface Cell {
  text: string;
  color?: Color;
}

const ageColor = (iso: string, now: number): Color => {
  const days = (now - Date.parse(iso)) / 86_400_000;

  return !Number.isFinite(days) || days < 1 ? "green" : days < 3 ? "yellow" : "red";
};

const botCell = (bots: readonly ReviewerStatus[] | undefined, name: ReviewerStatus["name"], now: number, animated: boolean): Cell => {
  const b = bots?.find((x) => x.name === name);

  if (!b) return { text: name === "CodeRabbit" ? "" : ICON.Unknown, color: "grey" };
  const look = REVIEWER_LOOK[b.state];
  const text = `${look.icon}${b.detail ? ` ${b.detail}` : ""}`;

  return { text: b.state === "reviewing" && animated ? `${spinner(now)} ${b.detail ?? ""}`.trim() : text, color: look.color };
};

/** What each column of `r` shows. A conflict pulses between two glyphs of one width when `animated`. */
export function cellsFor(r: PrRow, now: number, animated: boolean): Record<Key, Cell> {
  const merge = conflictLook(r.mergeable);
  const conflict = r.mergeable === "CONFLICTING";
  const ci = ciLook(r.ci);

  return {
    merge: { text: `${conflict && animated ? alternate(HEALTH_LOOK.conflict.icon, HEALTH_LOOK.conflict.alt, now) : merge.icon} ${conflict ? "conflict" : merge.label}`.slice(0, 11), color: merge.color },
    repo: { text: r.repo, color: "cyan" },
    num: { text: String(r.number), color: "grey" },
    ci: { text: r.ci === "pending" && animated ? spinner(now) : ci.icon, color: ci.color },
    copilot: botCell(r.bots, "Copilot", now, animated),
    rabbit: botCell(r.bots, "CodeRabbit", now, animated),
    env: envCell(r, now, animated),
    via: group(r) === "team" ? { text: teamNames(r.via), color: "yellow" } : { text: "you", color: "green" },
    author: { text: r.author, color: "purple" },
    age: { text: age(r.updatedAt, now), color: ageColor(r.updatedAt, now) },
  };
}

const group = groupOf;

/** The review column: nothing for a request with no environment; else where its preparation is and how many findings will be sent. */
export function envCell(r: PrRow, now: number, animated: boolean): Cell {
  const e = r.review;

  if (!e) return { text: "", color: "grey" };

  switch (e.status) {
    case "queued":
      return { text: "· queued", color: "grey" };
    case "preparing":
      return { text: `${animated ? spinner(now) : "…"} prep`, color: "yellow" };
    case "ready":
      return { text: `● ${e.kept}/${e.total}`, color: e.total === 0 ? "green" : "cyan" };
    case "approved":
      return { text: "✓ approved", color: "green" };
    default:
      return { text: "✓ posted", color: "green" };
  }
}

/** `org/core, org/infra` as `core, infra`: the filter keeps one owner, so the org is noise. */
export const teamNames = (via: string | undefined): string => (via ? via.split(", ").map((t) => t.split("/").pop()).join(", ") : "team");

const hasMotion = (r: PrRow) => r.review?.status === "preparing" || r.mergeable === "CONFLICTING" || r.ci === "pending" || (r.bots ?? []).some((b) => b.state === "reviewing");

/** A fitted piece of a row; no colour is the default text. */
interface Part {
  text: string;
  color?: Color | undefined;
}

/** One table row: coloured cells, or plain text in inverse when selected. A draft or a silenced row is dim. */
export function rowText(r: PrRow, cols: readonly Column[], inner: number, selected: boolean, now: number, animated: boolean, silenced = false): string {
  const cells = cellsFor(r, now, animated);
  const titleWidth = Math.max(1, inner - cols.reduce((n, c) => n + c.width + 1, 0));
  const parts: Part[] = [...cols.map((c) => ({ text: fit(cells[c.key].text, c.width), color: cells[c.key].color })), { text: fit(silencedTitle(`${stackPrefix(r)}${r.title}`, silenced), titleWidth) }];

  if (selected) return inverse(parts.map((p) => p.text).join(" "));
  const style = (p: Part) => (r.draft || silenced ? dim(p.color ? colorize(p.text, p.color) : p.text) : p.color ? colorize(p.text, p.color) : p.text);

  return parts.map(style).join(" ");
}

const headerText = (cols: readonly Column[], inner: number) =>
  dim(fit([...cols.map((c) => c.title.padEnd(c.width)), "title"].join(" "), inner));

const EMPTY = "nothing waiting for your review";

const GROUP_COLOR: Record<Group, Color> = { direct: "cyan", team: "yellow" };

/** One screen line of the list: a section header, or the PR at `row` of the ordered rows. */
type Line = { header: Group; count: number } | { row: number };

/** The ordered rows as screen lines: a header before each group that has rows, direct requests first. */
export function linesOf(rows: readonly PrRow[]): Line[] {
  const groups = split(rows);
  const direct = groups.direct.length;

  return (["direct", "team"] as const).flatMap((g): Line[] => {
    const list = groups[g];
    const first = g === "direct" ? 0 : direct;

    return list.length ? [{ header: g, count: prsIn(list) }, ...list.map((_, i) => ({ row: first + i }))] : [];
  });
}

const scroll = (rows: readonly PrRow[], selected: number, offset: number, body: number): number => scrollLines(linesOf(rows), selected, offset, body);

const legend = (sort: SortMode) => legendOf(Keyset.reviews, { [Action.Enter]: "", [Action.Sort]: `sort: ${SORT_LABEL[sort]}`, [Action.View]: "diff", [Action.Expand]: "stack", [Action.NextTable]: "", [Action.Open]: "web" });

/** The Pull Request Reviews panel as screen rows: one table, the requests asked of you above those asked of your teams, each under its own header. Pure, so it is snapshot-tested. */
function render(rows: readonly PrRow[], { selected, offset, height, width, message, now, sort = DEFAULT_REVIEWS_SORT, silenced = new Set() }: ViewState): string[] {
  const inner = width - 4;
  const cols = columnsFor(inner);
  const ordered = order(rows);
  const body = Math.max(1, height - CHROME);
  const busy = message.startsWith("refreshing");
  const title = `${busy ? `${spinner(now)} ` : ""}Pull Request Reviews`;
  const visible = linesOf(rows).slice(offset, offset + body);

  const drawn = visible.map((line) => {
    if ("header" in line) {
      return boxRow(bold(colorize(fit(`${GROUPS[line.header].title} (${line.count})`, inner), GROUP_COLOR[line.header])));
    }

    const r = ordered[line.row]!;

    return boxRow(rowText(r, cols, inner, line.row === selected, now, true, silenced.has(r.url)));
  });

  const padding = Array.from({ length: body - visible.length }, (_, i) => boxRow(rows.length === 0 && i === 0 ? dim(fit(EMPTY, inner)) : fit("", inner)));
  const footer = message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(legend(sort), inner));
  const { direct, team } = split(rows);
  const parts = [`${prsIn(direct)} ${GROUPS.direct.unit}`, `${prsIn(team)} ${GROUPS.team.unit}`];

  return [boxTop(title, width), boxRow(headerText(cols, inner)), ...drawn, ...padding, boxRow(footer), boxBottom(width, parts.join(" · "), direct.length ? "cyan" : "yellow")];
}

export const reviewsView: PrView = { order, scroll, render, animated: (rows) => rows.some(hasMotion) };
