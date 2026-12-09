import { Action, Keyset, legendOf } from "./keys";
import { type HumanInput, readHumanInputs, searchHumanInputs } from "./human-input";
import { bucketOf, type HumanStats, HUMAN_BUCKET_LABELS, meanChars, unanswered } from "./human-stats";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { boxBottom, boxRow, boxTop, bold, dim, fit, inverse } from "./term";
import { VIEW_CHROME } from "./perf-views";
import { historyStore } from "./history";
import { Stage } from "./progress";

/** Rows the human view's frame uses besides its body: a denials-style frame plus the distribution line. */
export const HUMAN_CHROME = VIEW_CHROME + 1;

/** The human view's columns: when it was sent, where, how long, and what it said. */
export const HUMAN_COLUMNS: readonly Column<HumanInput>[] = [
  { id: "when", label: "when", kind: ColumnKind.Number, value: (r) => r.at },
  { id: "ws", label: "ws", kind: ColumnKind.String, value: (r) => r.ws },
  { id: "merged", label: "merged", kind: ColumnKind.Number, value: (r) => r.merged },
  { id: "chars", label: "chars", kind: ColumnKind.Count, value: (r) => r.chars },
  { id: "text", label: "text", kind: ColumnKind.String, value: (r) => r.text },
];

/** The columns `s` steps through, in order. */
export const HUMAN_PRESETS: readonly string[] = ["when", "merged", "chars", "ws"];

/** The sort the view starts in: newest first. */
export const HUMAN_DEFAULT: SortState = { column: "when", desc: true };

/** The rows matching `query`, ordered by `sort`. Equal rows keep the newest-first order. */
export function listHuman(rows: readonly HumanInput[], query: string, sort: SortState | undefined = HUMAN_DEFAULT): HumanInput[] {
  return sortRows(searchHumanInputs(rows, query), HUMAN_COLUMNS, sort);
}

/** When each workspace's work merged: its newest `merged` stage record. */
export function mergedAt(read: (ws: string) => readonly { kind: string; at: number; stage?: string }[], workspaces: Iterable<string>): Map<string, number> {
  const out = new Map<string, number>();

  for (const ws of workspaces) {
    for (const r of read(ws)) if (r.kind === "stage" && r.stage === Stage.Merged && r.at > (out.get(ws) ?? 0)) out.set(ws, r.at);
  }

  return out;
}

/** The stored prompts of the last `ms` (all of them when undefined), read from the local store, each with the time its workspace merged when it did. */
export function readHumanRows(meta: string, ms: number | undefined, now = Date.now(), read: (ws: string) => readonly { kind: string; at: number; stage?: string }[] = (ws) => historyStore().read(ws)): HumanInput[] {
  const rows = readHumanInputs(meta, ms === undefined ? 0 : now - ms);
  const merged = mergedAt(read, new Set(rows.map((r) => r.ws)));

  return rows.map((r) => (merged.has(r.ws) ? { ...r, merged: merged.get(r.ws) } : r));
}

/** `MM-DD HH:MM` in local time. */
export function stamp(at: number): string {
  const d = new Date(at);
  const p = (n: number) => String(n).padStart(2, "0");

  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** One line of a prompt: line breaks and runs of spaces become single spaces. */
export const oneLine = (text: string): string => text.replace(/[\x00-\x20\x7f-\x9f]+/g, " ").trim();

/** `text` cut into lines of at most `width` characters, at most `max` of them (the last ends in an ellipsis when cut). */
export function wrap(text: string, width: number, max: number): string[] {
  const flat = oneLine(text);
  const out: string[] = [];

  for (let at = 0; at < flat.length && out.length < max; at += width) out.push(flat.slice(at, at + width));

  if (out.length === max && flat.length > width * max) out[max - 1] = out[max - 1]!.slice(0, Math.max(0, width - 1)) + "…";

  return out;
}

/** The involvement summary line shown under the list. */
export function humanFooter(h: HumanStats): string {
  const asked = h.questionsAsked + h.permissionsAsked;
  const answered = h.questionsAnswered + h.permissionsAnswered;
  const open = unanswered(h.questionsAsked, h.questionsAnswered, h.questionsDeclined) + unanswered(h.permissionsAsked, h.permissionsAnswered, h.permissionsDeclined);

  return `prompts ${h.prompts}${h.measured ? ` · mean ${Math.round(meanChars(h))} max ${h.maxChars} chars` : ""} · asked ${asked}, answered ${answered}, unanswered ${open}`;
}

/** The lengths of the listed prompts as bucket counts, for the distribution line. */
export function lengthBuckets(rows: readonly HumanInput[]): string {
  const counts = HUMAN_BUCKET_LABELS.map(() => 0);

  for (const r of rows) counts[bucketOf(r.chars)]!++;

  return HUMAN_BUCKET_LABELS.map((l, i) => `${l} ${counts[i]}`).join("  ");
}

/** The human wordings view as screen rows: one row per prompt; the selected one's full text (cut to three lines) shows below. */
export function renderHuman(list: readonly HumanInput[], selected: number, offset: number, height: number, width: number, windowLabel: string, sort: SortState | undefined, query: string, searching: boolean, stats: HumanStats, message = ""): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - HUMAN_CHROME);
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, sort, id);
  const textWidth = Math.max(10, inner - 48);
  const header = `${mark("when", "when".padEnd(11), "when")} ${mark("ws", "ws".padEnd(18), "ws")} ${mark("merged", "merged".padEnd(11), "merged")} ${mark("chars", "chars".padStart(6), "chars")}  ${mark("text", "text", "text")}`;
  const find = searching ? ` · search: ${query}▏` : query ? ` · search: ${query}` : "";
  const rows: string[] = [boxTop(`Human input · ${windowLabel} · ${sortTitle(sort, HUMAN_COLUMNS) || "default order"}${find}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const text = fit(`${stamp(r.at).padEnd(11)} ${[...r.ws].slice(0, 18).join("").padEnd(18)} ${(r.merged === undefined ? "-" : stamp(r.merged)).padEnd(11)} ${String(r.chars).padStart(6)}  ${[...oneLine(r.text)].slice(0, textWidth).join("")}`, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit(query ? `nothing matches "${query}"` : "no input yet: what you type to an agent is kept here, on this machine only", inner)) : fit("", inner)));
  const picked = list[selected];
  const lines = picked ? wrap(picked.text, inner - 8, 3) : [];

  for (let i = 0; i < 3; i++) rows.push(boxRow(fit(lines[i] === undefined ? "" : `${i === 0 ? "text    " : "        "}${lines[i]}`, inner)));
  rows.push(boxRow(fit(lengthBuckets(list) + "   " + humanFooter(stats), inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfHuman, { [Action.Filter]: "search", [Action.Refresh]: "reload" })}   w window${searching ? "   enter keep · esc clear" : ""}`, inner))));
  rows.push(boxBottom(width, `${list.length} prompt${list.length === 1 ? "" : "s"}`));

  return rows;
}
