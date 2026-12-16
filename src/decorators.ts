import { createHash } from "node:crypto";
import type { DecoratorList, DecoratorSpec } from "./project-config";
import { SORT_LABEL, SORT_MODES, type SortMode } from "./sort-mode";
import { isDue } from "./stamp";
import { isJsonNumber, isJsonObject, isJsonString, type JsonObject, type JsonValue, parseJson } from "./json";
import { type Color, colorize, fit, isColor, stripControl, textWidth } from "./term";
import { naturalSort } from "./util";

/**
 * Decorators: commands named in the root `config.yml` that add badges, a sort and groups to the sidebar's workspace cards,
 * and badges and columns to the Tickets and Pull Requests lists (`src/decor-lists.ts`). A decorator gets a list's rows as
 * JSON on stdin and prints what it adds per row. Pure: the I/O (claiming a run, the child, the record files) is
 * `src/decorators-run.ts`.
 */

/** The lists a decorator decorates: its `lists`, else the sidebar's workspaces. */
export const listsOf = (spec: DecoratorSpec): readonly DecoratorList[] => spec.lists ?? ["workspaces"];

/** The decorators of `specs` (in config order) that decorate `list`. */
export const specsFor = (list: DecoratorList, specs: readonly DecoratorSpec[]): DecoratorSpec[] => specs.filter((s) => listsOf(s).includes(list));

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

/** A row's extra columns: column name to short text. */
export type DecorFields = Record<string, string>;

/** What a decorator says about one row (a workspace, a ticket, a PR). Every field is optional. */
export interface DecorRow {
  badges?: DecorBadge[];
  /** Lower first in this decorator's sort mode; a workspace with none goes last. Cards only. */
  sort?: number;
  /** The heading the card sits under in this decorator's group view. Cards only. */
  group?: string;
  /** Column name to short text, drawn as extra columns of the Tickets and Pull Requests lists. Lists only. */
  fields?: DecorFields;
}

/** `<meta>/decorators/<id>.json`: a decorator's last run. */
export interface DecorRecord {
  /** The key (`inputKey`) of the input the run was given. */
  key: string;
  /** When the run that wrote it started, in ms. */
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

/** Fields a row keeps from one decorator. */
export const MAX_FIELDS = 3;

/** Longest field name, which is its column's header. */
export const MAX_FIELD_NAME_COLS = 12;

/** Longest field value. */
export const MAX_FIELD_COLS = 16;

/** Narrowest a row's decorator badges are cut to before the text beside them gives way. */
export const MIN_BADGE_COLS = 6;

/** Longest error kept in a record, for the sidebar footer and `overbridge decorators ls`. */
export const MAX_ERROR_COLS = 200;

/** Most of a decorator's stdout that is read. */
export const MAX_OUTPUT_BYTES = 256 * 1024;

/** A decorator never starts twice within this long, even when its input keeps changing or a run exits at once. */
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

/** A row's fields: names and values cleaned and cut, a number written as text, the first `MAX_FIELDS` kept. */
function fieldsOf(raw: JsonValue | undefined) {
  const fields = new Map<string, string>();

  for (const [rawName, value] of isJsonObject(raw) ? Object.entries(raw) : []) {
    if (fields.size >= MAX_FIELDS) break;

    if (!isJsonString(value) && !isJsonNumber(value)) continue;
    const name = cleanText(rawName, MAX_FIELD_NAME_COLS);
    const text = cleanText(String(value), MAX_FIELD_COLS);

    if (name && text && !fields.has(name)) fields.set(name, text);
  }

  return Object.fromEntries(fields) satisfies DecorFields;
}

/** One row, keeping what is valid; undefined when nothing is. */
function rowOf(raw: JsonValue | undefined): DecorRow | undefined {
  if (!isJsonObject(raw)) return undefined;
  const row: DecorRow = {};
  const badges = badgesOf(raw.badges).slice(0, MAX_BADGES);

  if (badges.length) row.badges = badges;

  if (isJsonNumber(raw.sort)) row.sort = raw.sort;

  const group = isJsonString(raw.group) ? cleanText(raw.group, MAX_GROUP_COLS) : "";

  if (group) row.group = group;
  const fields = fieldsOf(raw.fields);

  if (Object.keys(fields).length) row.fields = fields;

  return Object.keys(row).length ? row : undefined;
}

/** `rows` (row key to row) keeping each valid row. */
const rowsOf = (rows: JsonObject): Record<string, DecorRow> =>
  Object.fromEntries(Object.entries(rows).flatMap(([name, raw]) => {
    const row = rowOf(raw);

    return row ? [[name, row] as const] : [];
  }));

/**
 * A decorator's stdout: one JSON object of row key (workspace name, ticket key, PR url) to `{ badges, sort, group, fields }`.
 * Anything else is an error; a row or field that is not valid is left out, so one bad row never costs the rest. Unknown
 * colours are dropped, as a button's are.
 */
export function parseDecoratorOutput(out: string): { rows: Record<string, DecorRow> } | { error: string } {
  let parsed: JsonValue;

  try {
    parsed = parseJson(out.trim() || "{}");
  } catch {
    return { error: "printed something that is not JSON" };
  }

  if (!isJsonObject(parsed)) return { error: "expected a JSON object of row key to { badges, sort, group, fields }" };

  return { rows: rowsOf(parsed) };
}

/** A record file of any shape: undefined unless it has a key, a time and rows. */
export function parseRecord(raw: JsonValue): DecorRecord | undefined {
  if (!isJsonObject(raw) || !isJsonString(raw.key) || !isJsonNumber(raw.at) || !isJsonObject(raw.rows)) return undefined;

  const record: DecorRecord = { key: raw.key, at: raw.at, rows: rowsOf(raw.rows) };
  // the error is a command's stderr: no control sequence reaches the footer or `ls`
  const error = isJsonString(raw.error) ? cleanText(raw.error, MAX_ERROR_COLS) : "";

  if (error) record.error = error;

  return record;
}

/**
 * `<meta>/decorators/<id>.started.json`: when a decorator's last run was claimed, and on which input. The claim writes it,
 * so a run that exits before it writes its record still counts as started, and is not started again on the next poll.
 */
export interface Started {
  key: string;
  at: number;
}

/** A start file of any shape: undefined unless it has a key and a time. */
export const parseStarted = (raw: JsonValue): Started | undefined => (isJsonObject(raw) && isJsonString(raw.key) && isJsonNumber(raw.at) ? { key: raw.key, at: raw.at } : undefined);

/** `<meta>/decorators/<id>.refresh.json`, which `overbridge decorators refresh` writes: when the refresh was asked for. */
export const parseRefresh = (raw: JsonValue): number | undefined => (isJsonObject(raw) && isJsonNumber(raw.at) ? raw.at : undefined);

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
 * Whether a decorator should run now, from its last start (`Started`, else the record a run wrote): it never started, its
 * input changed, that start is `refreshMs` old, or a refresh (`refreshAt`) was asked for at or after it. Never within
 * `MIN_RUN_GAP_MS` of the last start, so a decorator that keeps failing or exiting early is not rerun on every poll. A start
 * stamped ahead of `now` by more than an interval (the clock stepped back) counts as long ago (`src/stamp.ts`).
 */
export function runDue(last: Started | undefined, key: string, now: number, refreshMs: number, refreshAt?: number): boolean {
  if (!last) return true;

  if (!isDue(last.at, now, MIN_RUN_GAP_MS)) return false;

  if (refreshAt !== undefined && refreshAt >= last.at) return true;

  return last.key !== key || isDue(last.at, now, refreshMs);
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

/**
 * The sort to keep after a gather: a decorator's sort stays while that decorator is still configured, even after a run that
 * gave no sort (a fetch that failed quietly); once it is gone from the config, the first built-in mode. `configured` is
 * every configured decorator's id.
 */
export const offeredSort = (mode: SidebarSort, configured: readonly string[]): SidebarSort => (isDecorSort(mode) && !configured.includes(decorSortId(mode)) ? SORT_MODES[0] : mode);

/** The group view to keep after a gather, as `offeredSort` keeps a sort: while its decorator is configured; else the lanes. */
export const offeredGrouping = (current: string | undefined, configured: readonly string[]): string | undefined => (current !== undefined && configured.includes(current) ? current : undefined);

/** What the sort is called in the Workspaces title. */
export const sidebarSortLabel = (mode: SidebarSort): string => (isDecorSort(mode) ? `by ${decorSortId(mode)}` : SORT_LABEL[mode]);

/** What `compareByDecor` orders: a card's name and decor. */
export interface DecorSortable {
  name: string;
  decor?: Decor | undefined;
}

/** Orders cards by decorator `id`'s sort value, lower first; a card with none goes last; ties by name. */
export function compareByDecor(id: string): (a: DecorSortable, b: DecorSortable) => number {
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

/** A config group name as a heading: cleaned and cut as a printed group is; none when nothing is left or it is `NO_GROUP`. */
const configGroup = (g: string): string[] => {
  const name = cleanText(g, MAX_GROUP_COLS);

  return name && name !== NO_GROUP ? [name] : [];
};

/**
 * The headings of a group view, top to bottom: `listed` in order, then the others named, by name, then `NO_GROUP`. The
 * config's names are cleaned and cut as a printed group is (`MAX_GROUP_COLS`), and each heads once.
 */
export function groupOrder(listed: readonly string[], named: readonly string[]): string[] {
  const config = [...new Set(listed.flatMap(configGroup))];
  const rest = [...new Set(named)].filter((g) => !config.includes(g) && g !== NO_GROUP).sort(naturalSort);

  return [...config, ...rest, NO_GROUP];
}

/** The ids of `specs` (in config order) whose field `field` is set on any of `decors`. */
export function decoratorsGiving(specs: readonly DecoratorSpec[], decors: readonly (Decor | undefined)[], field: "sort" | "group"): string[] {
  return specs.flatMap((s) => (decors.some((d) => d?.[field][s.id] !== undefined) ? [s.id] : []));
}

/** Text with decorator badges after it, fitted to a width: the text as cut, the badges kept (each perhaps cut) and the padding. */
export interface Badged {
  text: string;
  badges: DecorBadge[];
  pad: string;
}

/**
 * `text` and `badges` fitted to `room` columns: the badges follow the text; a short room cuts them first, down to
 * `MIN_BADGE_COLS`, then the text. Shared by the sidebar's cards and the lists' title cells.
 */
export function fitWithBadges(text: string, badges: readonly DecorBadge[], room: number): Badged {
  const want = badges.reduce((n, b, i) => n + (i ? 1 : 0) + textWidth(b.text), 0);
  const badgeCols = Math.max(0, Math.min(want, Math.max(MIN_BADGE_COLS, room - textWidth(text) - 1), room - 1));
  const fitted = textWidth(text) + 1 + badgeCols <= room ? text : fit(text, Math.max(0, room - badgeCols - 1));
  const kept: DecorBadge[] = [];
  let used = 0;

  for (const b of badges) {
    const gap = kept.length ? 1 : 0;
    const left = badgeCols - used - gap;

    if (left <= 0) break;
    const cut = textWidth(b.text) <= left ? b.text : fit(b.text, left).trimEnd();

    if (!cut) break;
    kept.push(b.color ? { text: cut, color: b.color } : { text: cut });
    used += gap + textWidth(cut);

    if (cut !== b.text) break;
  }

  const shown = textWidth(fitted) + (kept.length ? 1 + used : 0);

  return { text: fitted, badges: kept, pad: " ".repeat(Math.max(0, room - shown)) };
}

/** Badges as plain text, with the space before them; "" with none. */
export const plainBadges = (badges: readonly DecorBadge[]): string => (badges.length ? ` ${badges.map((b) => b.text).join(" ")}` : "");

/** Badges each in its own colour, with the space before them; "" with none. */
export const paintedBadges = (badges: readonly DecorBadge[]): string => (badges.length ? ` ${badges.map((b) => (b.color ? colorize(b.text, b.color) : b.text)).join(" ")}` : "");
