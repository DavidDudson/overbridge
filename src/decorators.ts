import { createHash } from "node:crypto";
import type { DecoratorSpec } from "./project-config";
import { SORT_LABEL, SORT_MODES, type SortMode } from "./sort-mode";
import { isJsonNumber, isJsonObject, isJsonString, type JsonObject, type JsonValue, parseJson } from "./json";
import { type Color, fit, isColor, stripControl, textWidth } from "./term";
import { naturalSort } from "./util";

/**
 * Decorators: commands named in the root `config.yml` that add badges, a sort and groups to the sidebar's workspace cards.
 * A decorator gets the workspaces the sidebar already gathered as JSON on stdin and prints what it adds per workspace.
 * Pure: the I/O (claiming a run, the child, the record files) is `src/decorators-run.ts`.
 */

/** One claimed repo of a workspace, as a decorator sees it. */
export interface DecorInputRepo {
  repo: string;
  branch?: string;
  pr?: number;
}

/** One workspace, as a decorator sees it: what its sidebar card already shows. */
export interface DecorInputRow {
  name: string;
  /** The work item id (`ENG-123`, `#12`), when the card knows it. */
  item?: string;
  /** The card's title: `ENG-123: title`, else the workspace name. */
  title: string;
  /** The agent state (`busy`, `waiting`, `done`, ...), when one is recorded. */
  agent?: string;
  /** The sidebar group the card sits in (`needs you`, `working`, ...). */
  lane?: string;
  repos: DecorInputRepo[];
}

/** What a decorator reads on stdin. */
export interface DecorInput {
  workspaces: DecorInputRow[];
}

/** A short label on a card's status line. */
export interface DecorBadge {
  text: string;
  color?: Color;
}

/** What a decorator says about one workspace. Every field is optional. */
export interface DecorRow {
  badges?: DecorBadge[];
  /** Lower first in this decorator's sort mode; a workspace with none goes last. */
  sort?: number;
  /** The heading the card sits under in this decorator's group view. */
  group?: string;
}

/** `<meta>/decorators/<id>.json`: a decorator's last run. */
export interface DecorRecord {
  /** The key (`inputKey`) of the input the run was given. */
  key: string;
  /** When the last run started, in ms; 0 asks for a run on the next poll (`overbridge decorators refresh`). */
  at: number;
  /** By workspace name. After a failed run these are the last good run's rows. */
  rows: Record<string, DecorRow>;
  /** Why the last run failed, one line; absent after a run that worked. */
  error?: string;
}

/** Badges a card keeps from all its decorators together. */
export const MAX_BADGES = 4;

/** Longest badge text. */
export const MAX_BADGE_COLS = 32;

/** Longest group name. */
export const MAX_GROUP_COLS = 24;

/** Most of a decorator's stdout that is read. */
export const MAX_OUTPUT_BYTES = 256 * 1024;

/** A decorator never starts twice within this long, even when its input keeps changing. */
export const MIN_RUN_GAP_MS = 5_000;

/** The heading of the cards a group view's decorator gave no group. */
export const NO_GROUP = "other";

/**
 * A stable key of `input`, which says whether a record was made from it. Agent states and lanes change on every turn, so
 * they are given to the decorator but left out of the key: a run follows a change of workspaces, items, titles or claims at
 * once, and an agent's state on its next `refresh-seconds`.
 */
export const inputKey = (input: DecorInput): string =>
  createHash("sha1")
    .update(JSON.stringify(input.workspaces.map(({ name, item, title, repos }) => ({ name, item, title, repos }))))
    .digest("hex");

/** `text` on one line, without control characters, cut to `cols` columns; "" when nothing is left. */
export function cleanText(text: string, cols: number): string {
  const one = stripControl(text.replace(/\s+/g, " ")).trim();

  return textWidth(one) <= cols ? one : fit(one, cols).trimEnd();
}

function badgesOf(raw: JsonValue | undefined): DecorBadge[] {
  if (!Array.isArray(raw)) return [];

  return raw.flatMap((b): DecorBadge[] => {
    if (!isJsonObject(b) || !isJsonString(b.text)) return [];
    const text = cleanText(b.text, MAX_BADGE_COLS);

    if (!text) return [];

    return [isJsonString(b.color) && isColor(b.color) ? { text, color: b.color } : { text }];
  });
}

/** One workspace's row, keeping what is valid; undefined when nothing is. */
function rowOf(raw: JsonValue | undefined): DecorRow | undefined {
  if (!isJsonObject(raw)) return undefined;
  const row: DecorRow = {};
  const badges = badgesOf(raw.badges).slice(0, MAX_BADGES);

  if (badges.length) row.badges = badges;

  if (isJsonNumber(raw.sort)) row.sort = raw.sort;

  const group = isJsonString(raw.group) ? cleanText(raw.group, MAX_GROUP_COLS) : "";

  if (group) row.group = group;

  return Object.keys(row).length ? row : undefined;
}

/** `rows` (workspace name to row) keeping each valid row. */
const rowsOf = (rows: JsonObject): Record<string, DecorRow> =>
  Object.fromEntries(Object.entries(rows).flatMap(([name, raw]) => {
    const row = rowOf(raw);

    return row ? [[name, row] as const] : [];
  }));

/**
 * A decorator's stdout: one JSON object of workspace name to `{ badges, sort, group }`. Anything else is an error; a row
 * or field that is not valid is left out, so one bad row never costs the rest. Unknown colours are dropped, as a button's are.
 */
export function parseDecoratorOutput(out: string): { rows: Record<string, DecorRow> } | { error: string } {
  let parsed: JsonValue;

  try {
    parsed = parseJson(out.trim() || "{}");
  } catch {
    return { error: "printed something that is not JSON" };
  }

  if (!isJsonObject(parsed)) return { error: "expected a JSON object of workspace name to { badges, sort, group }" };

  return { rows: rowsOf(parsed) };
}

/** A record file of any shape: undefined unless it has a key, a time and rows. */
export function parseRecord(raw: JsonValue): DecorRecord | undefined {
  if (!isJsonObject(raw) || !isJsonString(raw.key) || !isJsonNumber(raw.at) || !isJsonObject(raw.rows)) return undefined;

  const record: DecorRecord = { key: raw.key, at: raw.at, rows: rowsOf(raw.rows) };

  if (isJsonString(raw.error) && raw.error) record.error = raw.error;

  return record;
}

/** The input file a sidebar writes for a run, `{ key, input }`. */
export interface InputFile {
  key: string;
  input: DecorInput;
}

const reposOf = (raw: JsonValue | undefined): DecorInputRepo[] =>
  Array.isArray(raw)
    ? raw.flatMap((r): DecorInputRepo[] => {
        if (!isJsonObject(r) || !isJsonString(r.repo)) return [];
        const repo: DecorInputRepo = { repo: r.repo };

        if (isJsonString(r.branch)) repo.branch = r.branch;

        if (isJsonNumber(r.pr)) repo.pr = r.pr;

        return [repo];
      })
    : [];

/** The input file read back; undefined unless it has a key and a list of workspaces, each with a name and a title. */
export function parseInputFile(raw: JsonValue): InputFile | undefined {
  if (!isJsonObject(raw) || !isJsonString(raw.key) || !isJsonObject(raw.input) || !Array.isArray(raw.input.workspaces)) return undefined;

  const workspaces = raw.input.workspaces.flatMap((w): DecorInputRow[] => {
    if (!isJsonObject(w) || !isJsonString(w.name) || !isJsonString(w.title)) return [];
    const row: DecorInputRow = { name: w.name, title: w.title, repos: reposOf(w.repos) };

    if (isJsonString(w.item)) row.item = w.item;

    if (isJsonString(w.agent)) row.agent = w.agent;

    if (isJsonString(w.lane)) row.lane = w.lane;

    return [row];
  });

  return { key: raw.key, input: { workspaces } };
}

/**
 * Whether a decorator should run now: it never has, or was asked to (`at` 0), or its input changed, or its rows are
 * `refreshMs` old. Never within `MIN_RUN_GAP_MS` of its last start, so a decorator that keeps failing is not rerun on every poll.
 */
export function isDue(record: DecorRecord | undefined, key: string, now: number, refreshMs: number): boolean {
  if (!record) return true;
  const age = now - record.at;

  if (age < MIN_RUN_GAP_MS) return false;

  return record.key !== key || age >= refreshMs;
}

/** What the decorators say about one card, merged in config order. */
export interface Decor {
  badges: DecorBadge[];
  /** Each decorator's sort value, by id. */
  sort: Record<string, number>;
  /** Each decorator's group, by id. */
  group: Record<string, string>;
}

/** `name`'s decor from the records of `specs` (in config order); undefined when no decorator said anything about it. */
export function decorOf(specs: readonly DecoratorSpec[], records: ReadonlyMap<string, DecorRecord | undefined>, name: string): Decor | undefined {
  const decor: Decor = { badges: [], sort: {}, group: {} };
  let said = false;

  for (const spec of specs) {
    const row = records.get(spec.id)?.rows[name];

    if (!row) continue;
    said = true;
    decor.badges.push(...(row.badges ?? []));

    if (row.sort !== undefined) decor.sort[spec.id] = row.sort;

    if (row.group !== undefined) decor.group[spec.id] = row.group;
  }

  decor.badges = decor.badges.slice(0, MAX_BADGES);

  return said ? decor : undefined;
}

/** The first failed decorator, as the sidebar footer's line: `decorator oli: timed out after 10s`. */
export function decorError(specs: readonly DecoratorSpec[], records: ReadonlyMap<string, DecorRecord | undefined>): string | undefined {
  const failed = specs.find((s) => records.get(s.id)?.error);

  return failed ? `decorator ${failed.id}: ${records.get(failed.id)!.error!}` : undefined;
}

/** A sidebar sort by a decorator's `sort` values: `decor:<id>`. */
export type DecorSort = `decor:${string}`;

/** How the sidebar orders its workspaces: a built-in mode, or a decorator's sort. */
export type SidebarSort = SortMode | DecorSort;

export const isDecorSort = (mode: SidebarSort): mode is DecorSort => mode.startsWith("decor:");

export const decorSortId = (mode: DecorSort): string => mode.slice("decor:".length);

/** The sort after `mode`: the built-in modes, then one per decorator in `ids` (those that gave a sort), wrapping. */
export function nextSidebarSort(mode: SidebarSort, ids: readonly string[]): SidebarSort {
  const order: SidebarSort[] = [...SORT_MODES, ...ids.map((id): DecorSort => `decor:${id}`)];
  const at = order.indexOf(mode);

  return order[(at + 1) % order.length] ?? SORT_MODES[0];
}

/** A sort that is no longer offered (its decorator stopped giving a sort) falls back to the first built-in mode. */
export const offeredSort = (mode: SidebarSort, ids: readonly string[]): SidebarSort => (isDecorSort(mode) && !ids.includes(decorSortId(mode)) ? SORT_MODES[0] : mode);

/** What the sort is called in the Workspaces title. */
export const sidebarSortLabel = (mode: SidebarSort): string => (isDecorSort(mode) ? `by ${decorSortId(mode)}` : SORT_LABEL[mode]);

/** Orders cards by decorator `id`'s sort value, lower first; a card with none goes last; ties by name. */
export function compareByDecor(id: string): (a: { name: string; decor?: Decor | undefined }, b: { name: string; decor?: Decor | undefined }) => number {
  return (a, b) => {
    const x = a.decor?.sort[id] ?? Infinity;
    const y = b.decor?.sort[id] ?? Infinity;

    return x === y ? naturalSort(a.name, b.name) : x < y ? -1 : 1;
  };
}

/** The group view after `current`: none (the lanes), then each decorator in `ids` (those that gave a group), wrapping. */
export function nextGrouping(current: string | undefined, ids: readonly string[]): string | undefined {
  if (!ids.length) return undefined;
  const at = current === undefined ? -1 : ids.indexOf(current);

  return at + 1 < ids.length ? ids[at + 1] : undefined;
}

/** The headings of a group view, top to bottom: `listed` in order, then the others named, by name, then `NO_GROUP`. */
export function groupOrder(listed: readonly string[], named: readonly string[]): string[] {
  const rest = [...new Set(named)].filter((g) => !listed.includes(g) && g !== NO_GROUP).sort(naturalSort);

  return [...listed.filter((g) => g !== NO_GROUP), ...rest, NO_GROUP];
}

/** The ids of `specs` (in config order) whose field `field` is set on any of `decors`. */
export function decoratorsGiving(specs: readonly DecoratorSpec[], decors: readonly (Decor | undefined)[], field: "sort" | "group"): string[] {
  return specs.flatMap((s) => (decors.some((d) => d?.[field][s.id] !== undefined) ? [s.id] : []));
}
