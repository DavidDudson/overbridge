/**
 * The turns panel's model, pure: one entry per turn of the ring (`turn-snapshot.ts`) joined with what the workspace's history
 * says happened in it (tool calls, checks), a tree of rows (a turn expands into its details and files), the selection
 * and the lines that draw it. The pane (`turns-run.ts`) feeds it and acts on the selection.
 */
import { TURNS_MAX_ROWS } from "./pane-widths";
import { checkFailed, type HistoryRecord, type UsageRecord } from "./history";
import { categoryOf, categoryTotals, type Category } from "./turn-category";
import { contextOf } from "./usage";
import { cell, COLORS, fit, inverse, dim, bold, textWidth } from "./term";
import type { RingTurn, TurnFile } from "./turn-snapshot";

export interface TurnEntry {
  at: number;
  endedAt?: number;
  /** The turn has not stopped. */
  running: boolean;
  prompt: string;
  durationMs: number;
  calls: number;
  /** Tool name and count, most used first. */
  tools: [string, number][];
  checks: number;
  failedChecks: number;
  /** What the turn was accomplishing (`categoryOf`). */
  category: Category;
  /** Skill names and Bash labels the turn ran. */
  labels: string[];
  /** Context plus output tokens of the turn's usage record, and its output alone; unset when it has none (running, or older history). */
  tokens?: number;
  output?: number;
  files: TurnFile[];
  added: number;
  deleted: number;
  /** The repo that holds most of the change; unset when no repo holds over half of it, or nothing changed. */
  repo?: string;
  /** Repos the turn touched. */
  repos: string[];
}

/** The repo holding more than half of the turn's changed lines (files when no line counts), the weights being per repo. */
export function dominantRepo(files: readonly TurnFile[]): string | undefined {
  const weight = new Map<string, number>();

  for (const f of files) weight.set(f.repo, (weight.get(f.repo) ?? 0) + f.added + f.deleted + 1);

  const total = [...weight.values()].reduce((n, w) => n + w, 0);
  const top = [...weight.entries()].sort((a, b) => b[1] - a[1])[0];

  return top && top[1] * 2 > total ? top[0] : undefined;
}

/** Entries newest first. `now` ends a running turn's duration and window. */
export function entriesOf(ring: readonly RingTurn[], records: readonly HistoryRecord[], now: number): TurnEntry[] {
  const usage = usageByTurn(ring, records);

  return ring.map((t, i) => entryOf(t, ring[i + 1]?.at ?? now, !t.end && i === ring.length - 1, records, usage.get(i) ?? [])).reverse();
}

/** How long after a turn's stop its usage record may land. */
const USAGE_LAG_MS = 10_000;

/**
 * Each usage record's turn, by ring index: the turn whose stop it follows (within `USAGE_LAG_MS`), since a new prompt can begin before the
 * record lands; else the turn running when it was written. A record belongs to exactly one turn.
 */
function usageByTurn(ring: readonly RingTurn[], records: readonly HistoryRecord[]): Map<number, UsageRecord[]> {
  const out = new Map<number, UsageRecord[]>();

  for (const r of records) {
    if (r.kind !== "usage") continue;

    const stopped = ring.findLastIndex((t) => t.endedAt !== undefined && t.endedAt <= r.at && r.at <= t.endedAt + USAGE_LAG_MS);
    const at = stopped >= 0 ? stopped : ring.findLastIndex((t) => t.at <= r.at);

    if (at >= 0) out.set(at, [...(out.get(at) ?? []), r]);
  }

  return out;
}

/** One turn. `next` is when the following turn began (or now), which bounds a turn that never recorded its stop. */
interface Tally {
  tools: Map<string, number>;
  labels: Set<string>;
  checks: number;
  failedChecks: number;
}

/** The tool calls, labels and check runs in `records` between `from` and `to`. */
function tallyRecords(records: readonly HistoryRecord[], from: number, to: number): Tally {
  const tally: Tally = { tools: new Map(), labels: new Set(), checks: 0, failedChecks: 0 };

  for (const r of records) {
    if (r.at < from || r.at > to) continue;

    if (r.kind === "claude" && r.event === "PreToolUse" && r.tool) {
      tally.tools.set(r.tool, (tally.tools.get(r.tool) ?? 0) + 1);

      if (r.label) tally.labels.add(r.label);
    } else if (r.kind === "check") {
      tally.checks++;

      if (checkFailed(r)) tally.failedChecks++;
    }
  }

  return tally;
}

/** Context plus output tokens, and output tokens, summed over a turn's usage records; undefined with no records. */
function tokenTotals(usage: readonly UsageRecord[]): { tokens: number; output: number } | undefined {
  if (!usage.length) return undefined;

  return { tokens: usage.reduce((n, u) => n + contextOf(u) + u.output, 0), output: usage.reduce((n, u) => n + u.output, 0) };
}

/** One turn. `next` is when the following turn began (or now), which bounds a turn that never recorded its stop. */
function entryOf(t: RingTurn, next: number, running: boolean, records: readonly HistoryRecord[], usage: readonly UsageRecord[]): TurnEntry {
  const end = t.endedAt ?? next;
  const { tools, labels, checks, failedChecks } = tallyRecords(records, t.at, end);
  const totals = tokenTotals(usage);
  const files = t.files ?? [];
  const prompt = t.prompt ?? "(no prompt recorded)";
  const toolList = [...tools.entries()].sort((a, b) => b[1] - a[1]);

  const entry: TurnEntry = {
    at: t.at,
    running,
    prompt,
    category: categoryOf({ prompt, tools: toolList, labels: [...labels], checks, files: files.length }),
    labels: [...labels],
    durationMs: Math.max(0, end - t.at),
    calls: [...tools.values()].reduce((n, c) => n + c, 0),
    tools: toolList,
    checks,
    failedChecks,
    files,
    added: files.reduce((n, f) => n + f.added, 0),
    deleted: files.reduce((n, f) => n + f.deleted, 0),
    repos: [...new Set(files.map((f) => f.repo))],
  };

  const repo = dominantRepo(files);

  if (t.endedAt !== undefined) entry.endedAt = t.endedAt;

  if (totals) Object.assign(entry, totals);

  if (repo) entry.repo = repo;

  return entry;
}

export type Row =
  | { kind: "turn"; turn: TurnEntry; expanded: boolean }
  | { kind: "detail"; turn: TurnEntry; text: string }
  | { kind: "file"; turn: TurnEntry; file: TurnFile };

/** Files an expanded turn lists before it says how many more there are. */
export const FILES_SHOWN = 12;

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });

function duration(ms: number): string {
  const s = Math.round(ms / 1000);

  if (s < 60) return `${s}s`;

  const m = Math.floor(s / 60);

  return m < 60 ? `${m}m${String(s % 60).padStart(2, "0")}s` : `${Math.floor(m / 60)}h${String(m % 60).padStart(2, "0")}m`;
}

/** The rows on screen: each turn, and under an expanded one its details and files. */
export function rowsOf(entries: readonly TurnEntry[], expanded: ReadonlySet<number>): Row[] {
  const rows: Row[] = [];

  for (const turn of entries) {
    const open = expanded.has(turn.at);

    rows.push({ kind: "turn", turn, expanded: open });

    if (!open) continue;

    rows.push({ kind: "detail", turn, text: `started ${clock(turn.at)}${turn.endedAt ? ` · stopped ${clock(turn.endedAt)}` : " · running"} · ${duration(turn.durationMs)}` });
    rows.push({ kind: "detail", turn, text: `category: ${turn.category}${turn.tokens === undefined ? "" : ` · ${compact(turn.tokens)} tokens (${compact(turn.output ?? 0)} out)`}` });
    rows.push({ kind: "detail", turn, text: turn.tools.length ? `tools: ${turn.tools.map(([t, n]) => `${t} ${n}`).join(" · ")}` : "no tool calls" });

    if (turn.checks) rows.push({ kind: "detail", turn, text: `checks: ${turn.checks}${turn.failedChecks ? ` (${turn.failedChecks} failed)` : ""}` });

    if (turn.repos.length) rows.push({ kind: "detail", turn, text: `repos: ${turn.repos.join(", ")}${turn.repo ? ` (mostly ${turn.repo})` : ""}` });

    for (const file of turn.files.slice(0, FILES_SHOWN)) rows.push({ kind: "file", turn, file });

    if (turn.files.length > FILES_SHOWN) rows.push({ kind: "detail", turn, text: `… ${turn.files.length - FILES_SHOWN} more files` });
  }

  return rows;
}

export interface TurnsState {
  /** The selected row's key: a turn's `at`, plus the file when a file row is selected. */
  sel: { at: number; file?: string } | undefined;
  expanded: ReadonlySet<number>;
}

export const keyOfRow = (r: Row): TurnsState["sel"] => (r.kind === "turn" ? { at: r.turn.at } : r.kind === "file" ? { at: r.turn.at, file: `${r.file.repo}/${r.file.path}` } : undefined);

const sameKey = (a: TurnsState["sel"], b: TurnsState["sel"]) => a?.at === b?.at && a?.file === b?.file;

/** The row index the selection names; the first row when it names none (a turn that left the ring, or no selection yet). */
export function selectedIndex(rows: readonly Row[], sel: TurnsState["sel"]): number {
  const at = rows.findIndex((r) => sameKey(keyOfRow(r), sel));

  return at < 0 ? 0 : at;
}

/** The rows the cursor can rest on: details are text only. */
const selectable = (r: Row) => r.kind !== "detail";

export type TurnsKey = "up" | "down" | "top" | "bottom" | "toggle" | "expand" | "collapse";

/** The state after a movement or expansion key. */
export function stepTurns(state: TurnsState, rows: readonly Row[], key: TurnsKey): TurnsState {
  if (!rows.length) return state;

  const at = selectedIndex(rows, state.sel);
  const row = rows[at]!;
  const moveTo = (i: number): TurnsState => ({ ...state, sel: keyOfRow(rows[i]!) });
  const order = rows.flatMap((r, i) => (selectable(r) ? [i] : []));

  if (key === "top") return moveTo(order[0]!);

  if (key === "bottom") return moveTo(order.at(-1)!);

  if (key === "up" || key === "down") {
    const next = key === "down" ? order.find((i) => i > at) : order.findLast((i) => i < at);

    return next === undefined ? state : moveTo(next);
  }

  const next = new Set(state.expanded);
  const turnAt = row.turn.at;
  const open = next.has(turnAt);

  if (key === "toggle") open ? next.delete(turnAt) : next.add(turnAt);
  else if (key === "expand") next.add(turnAt);
  else next.delete(turnAt);

  // a collapse from a file row lands on its turn, the file row being gone
  const sel = next.has(turnAt) ? state.sel : { at: turnAt };

  return { sel, expanded: next };
}

/** What the diff column should show for the selection: the turn's `at` (unset for the newest turn, which follows the live one) and the file to jump to. */
export interface DiffTargetOf {
  at: number | undefined;
  file?: TurnFile;
}

export function targetOf(rows: readonly Row[], sel: TurnsState["sel"], entries: readonly TurnEntry[]): DiffTargetOf | undefined {
  const row = rows[selectedIndex(rows, sel)];

  if (!row) return undefined;

  const newest = entries[0]?.at === row.turn.at;
  const target: DiffTargetOf = { at: newest ? undefined : row.turn.at };

  if (row.kind === "file") target.file = row.file;

  return target;
}

const sizeText = (t: TurnEntry) => (t.files.length ? `+${t.added} −${t.deleted}` : "—");

/** Column widths for `width` columns: everything but the description is fixed. */
const FIXED = { time: 5, cat: 12, took: 7, calls: 5, checks: 6, size: 12, files: 4 };

export const HEADER_ROWS = 1;

/** The rows the turns panel asks for to show `rowCount` list rows: the header, the rows and the footer, capped at `TURNS_MAX_ROWS` (the list scrolls past it). */
export const wantedRows = (rowCount: number): number => Math.min(TURNS_MAX_ROWS, HEADER_ROWS + Math.max(1, rowCount) + 1);

/** `1.2M`, `34k`, `870`. */
function compact(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;

  return n >= 1_000 ? `${Math.round(n / 1_000)}k` : String(n);
}

const percent = (part: number, whole: number) => (whole > 0 ? `${Math.round((part / whole) * 100)}%` : "");

/** The "Turn categories" panel: turns, time and tokens per category over the `entries`, with a total. */
export function renderCategories(entries: readonly TurnEntry[], width: number, height: number): string[] {
  const { rows, total } = categoryTotals(entries);
  const col = (s: string, w: number) => s.padStart(w);

  const line = (name: string, r: { turns: number; ms: number; tokens: number; output: number }) =>
    `  ${cell(name, 14)}${col(String(r.turns), 6)}${col(duration(r.ms), 9)}${col(percent(r.ms, total.ms), 6)}${col(compact(r.tokens), 9)}${col(percent(r.tokens, total.tokens), 6)}${col(compact(r.output), 9)}`;

  const out = [bold(fit(`Turn categories · last ${entries.length} turn${entries.length === 1 ? "" : "s"}`, width)), bold(fit(`  ${cell("category", 14)}${col("turns", 6)}${col("time", 9)}${col("%", 6)}${col("tokens", 9)}${col("%", 6)}${col("output", 9)}`, width))];

  for (const r of rows) out.push(fit(line(r.category, r), width));

  out.push(bold(fit(line("total", total), width)));

  while (out.length < height - 1) out.push("");

  out.push(dim(fit("t back to turns · tokens are context plus output; running turns have none yet", width)));

  return out.slice(0, height);
}

const FOOTER = "j/k move  space expand  e editor  d diff  f focus diff  m mode  c context  t categories";

/** The columns and rows a pane has. */
export interface PaneSize {
  width: number;
  height: number;
}

/** The panel's lines: a header, the rows from `top`, a footer. Row `i` of `rows` is drawn at line `i - top + 1`. */
export function renderTurns(rows: readonly Row[], state: TurnsState, size: PaneSize, top: number, note?: string): string[] {
  const { width, height } = size;
  const gap = 2;
  const fixed = Object.values(FIXED).reduce((n, w) => n + w + gap, 0) + 2;
  const desc = Math.max(8, width - fixed);
  const head = `  ${cell("time", FIXED.time)}${" ".repeat(gap)}${cell("turn", desc)}${" ".repeat(gap)}${cell("category", FIXED.cat)}${" ".repeat(gap)}${cell("took", FIXED.took)}${" ".repeat(gap)}${cell("tools", FIXED.calls)}${" ".repeat(gap)}${cell("chk", FIXED.checks)}${" ".repeat(gap)}${cell("diff", FIXED.size)}${" ".repeat(gap)}${cell("files", FIXED.files)}`;
  const out = [bold(fit(head, width))];
  const sel = selectedIndex(rows, state.sel);
  const body = Math.max(1, height - HEADER_ROWS - 1);

  for (let i = top; i < Math.min(rows.length, top + body); i++) {
    const r = rows[i]!;
    let line: string;

    if (r.kind === "turn") {
      const t = r.turn;
      const hm = new Date(t.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
      const mark = r.expanded ? "▾" : "▸";
      const checks = t.checks ? `${t.checks}${t.failedChecks ? ` ${t.failedChecks}✗` : ""}` : "";

      line = [
        `${mark} ${cell(hm, FIXED.time)}`,
        cell(fit(t.running ? `● ${t.prompt}` : t.prompt, desc), desc),
        cell(t.category, FIXED.cat),
        cell(duration(t.durationMs), FIXED.took),
        cell(String(t.calls), FIXED.calls),
        cell(checks, FIXED.checks),
        cell(sizeText(t), FIXED.size),
        cell(t.files.length ? String(t.files.length) : "", FIXED.files),
      ].join(" ".repeat(gap));
    } else if (r.kind === "file") {
      line = `    ${fit(`${r.file.repo}/${r.file.path}`, Math.max(4, width - 22))}  \x1b[${COLORS.green}m+${r.file.added}\x1b[0m \x1b[${COLORS.red}m−${r.file.deleted}\x1b[0m`;
    } else {
      line = dim(`    ${r.text}`);
    }

    const padded = line + " ".repeat(Math.max(0, width - textWidth(line.replace(/\x1b\[[0-9;]*m/g, ""))));

    out.push(i === sel ? inverse(padded.replace(/\x1b\[[0-9;]*m/g, "")) : padded);
  }

  while (out.length < height - 1) out.push("");

  out.push(dim(fit(note ?? FOOTER, width)));

  return out;
}

/** The first row index to draw so the selection is in view of a `body`-row window starting at `top`. */
export function topFor(sel: number, top: number, body: number, count: number): number {
  const t = sel < top ? sel : sel >= top + body ? sel - body + 1 : top;

  return Math.max(0, Math.min(t, Math.max(0, count - body)));
}
