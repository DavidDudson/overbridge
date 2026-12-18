import { Action, Keyset, legendOf } from "./keys";
import { type HumanInput, readHumanInputs, searchHumanInputs } from "./human-input";
import { bucketOf, type HumanStats, HUMAN_BUCKET_LABELS, meanChars, unanswered } from "./human-stats";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { boxBottom, boxRow, boxTop, bold, dim, fit, inverse } from "./term";
import { VIEW_CHROME, type ListCursor, type ViewFrame } from "./perf-views";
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
function stamp(at: number): string {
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

/** What the human view's search box holds. */
export interface HumanSearch {
  query: string;
  searching: boolean;
}

const cell = (sort: SortState | undefined, label: string, padded: string, id: string) => markCell(padded, label, sort, id);

const headerLine = (sort: SortState | undefined): string =>
  `${cell(sort, "when", "when".padEnd(11), "when")} ${cell(sort, "ws", "ws".padEnd(18), "ws")} ${cell(sort, "merged", "merged".padEnd(11), "merged")} ${cell(sort, "chars", "chars".padStart(6), "chars")}  ${cell(sort, "text", "text", "text")}`;

const searchNote = (s: HumanSearch): string => {
  if (s.searching) return ` · search: ${s.query}▏`;

  return s.query ? ` · search: ${s.query}` : "";
};

const rowText = (r: HumanInput, textWidth: number): string =>
  `${stamp(r.at).padEnd(11)} ${[...r.ws].slice(0, 18).join("").padEnd(18)} ${(r.merged === undefined ? "-" : stamp(r.merged)).padEnd(11)} ${String(r.chars).padStart(6)}  ${[...oneLine(r.text)].slice(0, textWidth).join("")}`;

/** The list rows, padded with blank rows to `body` (the first says why when the list is empty). */
function listBody(list: readonly HumanInput[], cursor: ListCursor, body: number, inner: number, query: string): string[] {
  const rows: string[] = [];
  const textWidth = Math.max(10, inner - 48);
  const visible = list.slice(cursor.offset, cursor.offset + body);

  for (const [i, r] of visible.entries()) {
    const text = fit(rowText(r, textWidth), inner);
    rows.push(boxRow(cursor.offset + i === cursor.selected ? inverse(text) : text));
  }

  const empty = query ? `nothing matches "${query}"` : "no input yet: what you type to an agent is kept here, on this machine only";

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit(empty, inner)) : fit("", inner)));

  return rows;
}

/** Three lines of the selected prompt's full text. */
function previewRows(picked: HumanInput | undefined, inner: number): string[] {
  const lines = picked ? wrap(picked.text, inner - 8, 3) : [];

  return [0, 1, 2].map((i) => boxRow(fit(lines[i] === undefined ? "" : `${i === 0 ? "text    " : "        "}${lines[i]}`, inner)));
}

/** The human wordings view as screen rows: one row per prompt; the selected one's full text (cut to three lines) shows below. */
export function renderHuman(list: readonly HumanInput[], cursor: ListCursor, frame: ViewFrame, search: HumanSearch, stats: HumanStats): string[] {
  const { width, sort, message = "" } = frame;
  const inner = width - 4;
  const body = Math.max(1, frame.height - HUMAN_CHROME);
  const title = `Human input · ${frame.windowLabel} · ${sortTitle(sort, HUMAN_COLUMNS) || "default order"}${searchNote(search)}`;
  const legend = `${legendOf(Keyset.perfHuman, { [Action.Filter]: "search", [Action.Refresh]: "reload" })}   w window${search.searching ? "   enter keep · esc clear" : ""}`;

  return [
    boxTop(title, width),
    boxRow(dim(fit(headerLine(sort), inner))),
    ...listBody(list, cursor, body, inner, search.query),
    ...previewRows(list[cursor.selected], inner),
    boxRow(fit(lengthBuckets(list) + "   " + humanFooter(stats), inner)),
    boxRow(message ? bold(fit(message, inner)) : dim(fit(legend, inner))),
    boxBottom(width, `${list.length} prompt${list.length === 1 ? "" : "s"}`),
  ];
}
