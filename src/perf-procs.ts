import { Action, Keyset, legendOf } from "./keys";
import { formatCpu, formatKb, GroupKind, type ProcNode, type UsageGroup, type UsageSnapshot } from "./proc-usage";
import { bold, boxBottom, boxRow, boxTop, colorize, dim, fit, inverse } from "./term";
import { VIEW_CHROME } from "./perf-views";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";

/** The perf tab's process view: one row per workspace (htop style), with its process tree when expanded. Pure. */

/** The group rows' columns: what the header cells are and how each sorts. */
export const PROC_COLUMNS: readonly Column<UsageGroup>[] = [
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (g) => g.name },
  { id: "procs", label: "procs", kind: ColumnKind.Count, value: (g) => g.procs },
  { id: "cpu", label: "cpu", kind: ColumnKind.Number, value: (g) => g.cpuPercent },
  { id: "mem", label: "mem", kind: ColumnKind.Number, value: (g) => g.rssKb },
];

/** The columns `s` steps through, in order. */
export const PROC_PRESETS: readonly string[] = ["cpu", "mem", "workspace"];

/** The sort the view starts in: busiest first. */
export const PROC_DEFAULT: SortState = { column: "cpu", desc: true };

/** One screen row: a group, a process under it, or a running subagent. `key` keeps the selection across samples. */
export interface ProcRow {
  key: string;
  /** The group the row is in, which space expands or collapses. */
  group: string;
  depth: number;
  text: string;
  kind: GroupKind;
  isGroup: boolean;
}

const NAME_CELLS = 32;
const BAR_CELLS = 10;

/** A CPU meter: one cell per tenth of a core, capped at the width. */
export function cpuBar(percent: number): string {
  const filled = Math.min(BAR_CELLS, Math.round(percent / 10));

  return `[${"|".repeat(filled)}${" ".repeat(BAR_CELLS - filled)}]`;
}

const URGENT: readonly GroupKind[] = [GroupKind.Stray, GroupKind.Gone];

/** Strays and gone workspaces first, then each part in the chosen order; equal rows go by name. */
function sortGroups(groups: readonly UsageGroup[], sort: SortState | undefined): UsageGroup[] {
  const byName = groups.toSorted((a, b) => a.name.localeCompare(b.name));
  const urgent = byName.filter((g) => URGENT.includes(g.kind));
  const rest = byName.filter((g) => !URGENT.includes(g.kind));

  return [...sortRows(urgent, PROC_COLUMNS, sort), ...sortRows(rest, PROC_COLUMNS, sort)];
}

const NOTE: Partial<Record<GroupKind, string>> = {
  [GroupKind.Stray]: "stray session: the live one does not reach it",
  [GroupKind.Gone]: "not in state: left by a removed workspace",
};

const cells = (name: string, procs: string, cpu: number, rssKb: number, extra: string) =>
  `${name.slice(0, NAME_CELLS).padEnd(NAME_CELLS)} ${procs.padStart(5)} ${formatCpu(cpu).padStart(6)} ${cpuBar(cpu)} ${formatKb(rssKb).padStart(6)}  ${extra}`;

/** The busiest process of a group, by CPU, for its row. */
function busiest(roots: readonly ProcNode[]): ProcNode | undefined {
  const all = (n: ProcNode): ProcNode[] => [n, ...n.children.flatMap(all)];

  return roots.flatMap(all).toSorted((a, b) => b.cpuPercent - a.cpuPercent || b.rssKb - a.rssKb)[0];
}

function treeRows(group: UsageGroup): ProcRow[] {
  const walk = (n: ProcNode, depth: number): ProcRow[] => [
    {
      key: `${group.name}:${n.pid}`,
      group: group.name,
      depth,
      text: cells(`${"  ".repeat(depth)}${n.pid} ${n.comm}`, "", n.cpuPercent, n.rssKb, n.label),
      kind: group.kind,
      isGroup: false,
    },
    ...n.children.toSorted((a, b) => b.cpuPercent - a.cpuPercent || a.pid - b.pid).flatMap((c) => walk(c, depth + 1)),
  ];

  const subagents = group.subagents.map((s) => ({
    key: `${group.name}:sub:${s.id}`,
    group: group.name,
    depth: 1,
    text: `${`  subagent ${s.type || "agent"}`.slice(0, NAME_CELLS).padEnd(NAME_CELLS)} ${s.id}`,
    kind: group.kind,
    isGroup: false,
  }));

  return [...group.roots.flatMap((r) => walk(r, 1)), ...subagents];
}

/** The rows on screen: each group, and under it its process tree when `tree` is on or the group is in `expanded`. */
export function procRows(snapshot: UsageSnapshot | undefined, o: { tree: boolean; expanded: ReadonlySet<string>; sort: SortState | undefined }): ProcRow[] {
  return sortGroups(snapshot?.groups ?? [], o.sort).flatMap((g) => {
    const top = busiest(g.roots);
    const subs = g.subagents.length ? `${g.subagents.length} subagent${g.subagents.length === 1 ? "" : "s"}  ` : "";
    const extra = NOTE[g.kind] ?? `${subs}${top ? `top: ${top.comm} ${formatCpu(top.cpuPercent)}` : ""}`;
    const open = o.tree !== o.expanded.has(g.name);
    const head: ProcRow = { key: g.name, group: g.name, depth: 0, text: cells(`${open ? "▾" : "▸"} ${g.name}`, String(g.procs), g.cpuPercent, g.rssKb, extra), kind: g.kind, isGroup: true };

    return open ? [head, ...treeRows(g)] : [head];
  });
}

/** Totals over every group, for the frame's footer. */
export function totals(snapshot: UsageSnapshot | undefined): { cpuPercent: number; rssKb: number; procs: number } {
  const groups = snapshot?.groups ?? [];

  return groups.reduce((t, g) => ({ cpuPercent: t.cpuPercent + g.cpuPercent, rssKb: t.rssKb + g.rssKb, procs: t.procs + g.procs }), { cpuPercent: 0, rssKb: 0, procs: 0 });
}

const tint = (row: ProcRow, text: string) => {
  if (row.kind === GroupKind.Stray || row.kind === GroupKind.Gone) {
    return colorize(text, "red");
  }

  return row.isGroup ? bold(text) : text;
};

/** The view as screen rows. */
export function renderProcs(
  rows: readonly ProcRow[],
  selected: number,
  offset: number,
  height: number,
  width: number,
  o: { snapshot: UsageSnapshot | undefined; sort: SortState | undefined; tree: boolean; message?: string; now: number },
): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - VIEW_CHROME);
  const state = o.sort;
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, state, id);
  const head = `${mark("workspace", "workspace".padEnd(NAME_CELLS), "workspace")} ${mark("procs", "procs".padStart(5), "procs")} ${mark("cpu", "cpu".padStart(6), "cpu")} ${"".padEnd(BAR_CELLS + 2)} ${mark("mem", "mem".padStart(6), "mem")}  busiest / note`;
  const age = o.snapshot ? `${Math.max(0, Math.round((o.now - o.snapshot.at) / 1000))}s ago` : "no sample yet";
  const out: string[] = [boxTop(`Processes · ${sortTitle(state, PROC_COLUMNS) || "default order"} · ${age}`, width), boxRow(dim(fit(head, inner)))];
  const visible = rows.slice(offset, offset + body);

  visible.forEach((row, i) => {
    const text = fit(row.text, inner);
    out.push(boxRow(offset + i === selected ? inverse(text) : tint(row, text)));
  });

  for (let i = visible.length; i < body; i++) {
    out.push(boxRow(rows.length === 0 && i === 0 ? dim(fit("no processes sampled yet: the server samples every 10 s", inner)) : fit("", inner)));
  }

  const t = totals(o.snapshot);
  out.push(boxRow(fit(`total   ${t.procs} processes   cpu ${formatCpu(t.cpuPercent)}   mem ${formatKb(t.rssKb)}`, inner)));
  out.push(boxRow(fit("", inner)));
  out.push(boxRow(fit("", inner)));
  const legend = `${legendOf(Keyset.perfProcs, { [Action.Expand]: "expand" })}   t tree ${o.tree ? "off" : "on"}`;
  out.push(boxRow(o.message ? bold(fit(o.message, inner)) : dim(fit(legend, inner))));
  out.push(boxBottom(width, `${o.snapshot?.groups.length ?? 0} groups`));

  return out;
}
