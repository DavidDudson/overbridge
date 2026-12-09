import { actionedRate, findingsStats, type FindingsStats, noiseRate, overlapRate, percent, type StatsRow, topReasons, uniqueRate } from "./findings";
import { readFindings } from "./findings-cmd";
import { Action, Keyset, legendOf } from "./keys";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { bold, boxBottom, boxRow, boxTop, dim, fit, inverse } from "./term";

/**
 * The Stats tab's findings view: per review source, reviewer or category, how many findings there were, how many were acted on, how many
 * were noise (not acted on for a reason that wasted the author's time), and how much each overlaps the other sources. Folded from the
 * findings store, so it needs no field in perf.json.
 */

/** What a row is. */
export type FindingsMode = "source" | "reviewer" | "category";

export const FINDINGS_MODES: readonly FindingsMode[] = ["source", "reviewer", "category"];

export const FINDING_COLUMNS: readonly Column<StatsRow>[] = [
  { id: "key", label: "name", kind: ColumnKind.String, value: (r) => r.key },
  { id: "found", label: "found", kind: ColumnKind.Count, value: (r) => r.findings },
  { id: "actioned", label: "actioned", kind: ColumnKind.Number, value: (r) => actionedRate(r) },
  { id: "noise", label: "noise", kind: ColumnKind.Number, value: (r) => noiseRate(r) },
  { id: "open", label: "open", kind: ColumnKind.Count, value: (r) => r.pending },
  { id: "overlap", label: "overlap", kind: ColumnKind.Number, value: (r) => overlapRate(r) },
  { id: "unique", label: "unique", kind: ColumnKind.Number, value: (r) => uniqueRate(r) },
  { id: "ignored", label: "ignored", kind: ColumnKind.Count, value: (r) => r.ignored },
];

export const FINDING_PRESETS: readonly string[] = ["noise", "found", "overlap", "actioned", "ignored"];

/** Noisiest first. */
export const FINDING_DEFAULT: SortState = { column: "noise", desc: true };

export interface FindingsView {
  stats: FindingsStats;
}

/** The stats for the window that starts at `sinceMs` (0 for all). */
export function findingsView(sinceMs: number, now = Date.now()): FindingsView {
  const { findings, links } = readFindings({ days: sinceMs === 0 ? 36_500 : Math.max(1, Math.ceil((now - sinceMs) / 86_400_000)) }, now);

  return { stats: findingsStats(findings, links) };
}

export const findingRows = (v: FindingsView, mode: FindingsMode): StatsRow[] => (mode === "source" ? v.stats.sources : mode === "reviewer" ? v.stats.reviewers : v.stats.categories);

export const listFindings = (rows: readonly StatsRow[], sort: SortState | undefined = FINDING_DEFAULT): StatsRow[] => sortRows([...rows], FINDING_COLUMNS, sort);

const pc = (n: number | undefined) => (n === undefined ? "-" : `${n}%`);

const NAME = 30;

const line = (r: StatsRow, inner: number) => {
  const w = Math.max(NAME, 12);

  return [r.key.slice(0, w).padEnd(w), String(r.findings).padStart(5), pc(actionedRate(r)).padStart(8), pc(noiseRate(r)).padStart(5), String(r.pending).padStart(5), pc(overlapRate(r)).padStart(7), pc(uniqueRate(r)).padStart(6), String(r.ignored).padStart(7), topReasons(r, 2)].join(" ").slice(0, Math.max(inner, 0));
};

/** The findings view as screen rows: the selected row's reasons, then the overlap of the sources. */
export function renderFindings(view: FindingsView, mode: FindingsMode, list: readonly StatsRow[], selected: number, offset: number, height: number, width: number, windowLabel: string, sort: SortState | undefined, chrome: number, message = ""): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - chrome - 2);
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, sort, id, false);
  const header = [mark("name", "name".padEnd(NAME), "key"), mark("found", "found".padStart(5), "found"), mark("actioned", "actioned".padStart(8), "actioned"), mark("noise", "noise".padStart(5), "noise"), mark("open", "open".padStart(5), "open"), mark("overlap", "overlap".padStart(7), "overlap"), mark("unique", "unique".padStart(6), "unique"), mark("ignored", "ignored".padStart(7), "ignored"), "top reasons"].join(" ");
  const rows: string[] = [boxTop(`Review findings by ${mode} · ${windowLabel} · ${sortTitle(sort, FINDING_COLUMNS) || "default order"}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const text = fit(line(r, inner), inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no findings recorded in this window", inner)) : fit("", inner)));
  const { sources, cells } = view.stats.matrix;
  const r = list[selected];

  const matrix = sources.length > 1 ? "overlap " + sources.map((a, i) => `${a}: ${sources.map((b, j) => (i === j ? "" : `${b} ${percent(cells[i]?.[j] ?? 0, cells[i]?.[i] ?? 0)}%`)).filter(Boolean).join(", ")}`).join(" | ") : "overlap: only one source has findings";

  rows.push(boxRow(fit(r ? `${r.key}: ${r.actioned} actioned, ${r.notActioned} not actioned (${topReasons(r, 6) || "no reasons"}), ${r.uniqueActioned} actioned that no one else raised` : "", inner)));
  rows.push(boxRow(fit(matrix, inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfFindings, { [Action.Sort]: "order", [Action.Enter]: "source/reviewer/category", [Action.Refresh]: "reload" })}   w window`, inner))));
  rows.push(boxBottom(width, `${view.stats.total} findings, ${view.stats.crossSource} raised by several sources`));

  return rows;
}
