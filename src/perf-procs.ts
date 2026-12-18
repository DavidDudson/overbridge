import { Action, Keyset, legendOf } from "./keys";
import { formatCpu, formatKb, GroupKind, type ProcNode, type UsageGroup, type UsageSnapshot } from "./proc-usage";
import { bold, boxBottom, boxRow, boxTop, colorize, dim, fit, inverse } from "./term";
import { VIEW_CHROME, type ListCursor, type ViewFrame } from "./perf-views";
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
function totals(snapshot: UsageSnapshot | undefined): { cpuPercent: number; rssKb: number; procs: number } {
  const groups = snapshot?.groups ?? [];

  return groups.reduce((t, g) => ({ cpuPercent: t.cpuPercent + g.cpuPercent, rssKb: t.rssKb + g.rssKb, procs: t.procs + g.procs }), { cpuPercent: 0, rssKb: 0, procs: 0 });
}

const tint = (row: ProcRow, text: string) => {
  if (row.kind === GroupKind.Stray || row.kind === GroupKind.Gone) {
    return colorize(text, "red");
  }

  return row.isGroup ? bold(text) : text;
};

/** What the process view shows besides its rows: the sample, whether trees are open, and the time its age is read against. */
export interface ProcsState {
  snapshot: UsageSnapshot | undefined;
  tree: boolean;
  now: number;
}

const procsHeader = (sort: SortState | undefined): string => {
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, sort, id);

  return `${mark("workspace", "workspace".padEnd(NAME_CELLS), "workspace")} ${mark("procs", "procs".padStart(5), "procs")} ${mark("cpu", "cpu".padStart(6), "cpu")} ${"".padEnd(BAR_CELLS + 2)} ${mark("mem", "mem".padStart(6), "mem")}  busiest / note`;
};

/** The list rows, padded with blank rows to `body`. */
function procsBody(rows: readonly ProcRow[], cursor: ListCursor, body: number, inner: number): string[] {
  const out: string[] = [];
  const visible = rows.slice(cursor.offset, cursor.offset + body);

  visible.forEach((row, i) => {
    const text = fit(row.text, inner);
    out.push(boxRow(cursor.offset + i === cursor.selected ? inverse(text) : tint(row, text)));
  });

  for (let i = visible.length; i < body; i++) {
    out.push(boxRow(rows.length === 0 && i === 0 ? dim(fit("no processes sampled yet: the server samples every 10 s", inner)) : fit("", inner)));
  }

  return out;
}

/** The view as screen rows. */
export function renderProcs(rows: readonly ProcRow[], cursor: ListCursor, frame: ViewFrame, o: ProcsState): string[] {
  const { width, sort: state } = frame;
  const inner = width - 4;
  const body = Math.max(1, frame.height - VIEW_CHROME);
  const age = o.snapshot ? `${Math.max(0, Math.round((o.now - o.snapshot.at) / 1000))}s ago` : "no sample yet";
  const t = totals(o.snapshot);
  const legend = `${legendOf(Keyset.perfProcs, { [Action.Expand]: "expand" })}   t tree ${o.tree ? "off" : "on"}`;

  return [
    boxTop(`Processes · ${sortTitle(state, PROC_COLUMNS) || "default order"} · ${age}`, width),
    boxRow(dim(fit(procsHeader(state), inner))),
    ...procsBody(rows, cursor, body, inner),
    boxRow(fit(`total   ${t.procs} processes   cpu ${formatCpu(t.cpuPercent)}   mem ${formatKb(t.rssKb)}`, inner)),
    boxRow(fit("", inner)),
    boxRow(fit("", inner)),
    boxRow(frame.message ? bold(fit(frame.message, inner)) : dim(fit(legend, inner))),
    boxBottom(width, `${o.snapshot?.groups.length ?? 0} groups`),
  ];
}
