import { createHash } from "node:crypto";
import { type DecorBadge, type DecorFields, type DecorInput, type DecorRecord, fitWithBadges, MAX_BADGES, MAX_FIELD_COLS, paintedBadges, plainBadges } from "./decorators";
import type { JsonObject } from "./json";
import type { DecoratorSpec } from "./project-config";
import type { Ranked } from "./pm/worklist";
import type { PrReview, PrRow } from "./pr-rows";
import { fit, textWidth } from "./term";

/**
 * Decorators over the Tickets and Pull Requests lists (`lists: [tickets, prs]`): the rows each list hands a decorator, the
 * key that says whether a record was made from them, and what the decorators said merged into badges after a row's title
 * and extra columns before it. Pure: the runs are `decorateList` in `src/decorators-run.ts`, the drawing is the lists'.
 */

/** One ticket of the Tickets list, as a decorator sees it. Its row key is `key`, the item column's text. */
export interface DecorTicket {
  key: string;
  id: string;
  title: string;
  status: string;
  ready: boolean;
  repo: string;
  url: string;
  type?: string;
  labels: string[];
  epic?: string;
  epicTitle?: string;
}

/** What a decorator of the Tickets list reads on stdin. */
export interface TicketsInput {
  tickets: DecorTicket[];
}

/** One review of a PR: who, what they said, when, and the commit they reviewed (`PrReview`). */
export type DecorReview = PrReview;

/** One PR of the Pull Requests tab, as a decorator sees it. Its row key is `url`. */
export interface DecorPr {
  /** The table it is in: `mine` (my open PRs) or `reviews` (the reviews asked of me). */
  table: "mine" | "reviews";
  repo: string;
  number: number;
  url: string;
  title: string;
  author: string;
  draft: boolean;
  head?: string;
  decision?: string;
  /** The latest review of each reviewer, with the commit reviewed: read for the reviews table only. */
  reviews?: DecorReview[];
}

/** What a decorator of the Pull Requests tab reads on stdin. `viewer` is who `gh` is signed in as, when known. */
export interface PrsInput {
  viewer?: string;
  prs: DecorPr[];
}

export const ticketsInput = (rows: readonly Ranked[]): TicketsInput => ({
  tickets: rows.map((r) => {
    const t: DecorTicket = { key: r.key, id: r.id, title: r.title, status: r.status, ready: r.ready, repo: r.repo, url: r.url, labels: r.labels };

    if (r.type) t.type = r.type;

    if (r.epic) t.epic = r.epic;

    if (r.epicTitle) t.epicTitle = r.epicTitle;

    return t;
  }),
});

const prOf = (table: DecorPr["table"]) => (r: PrRow): DecorPr => {
  const pr: DecorPr = { table, repo: r.repo, number: r.number, url: r.url, title: r.title, author: r.author, draft: r.draft };

  if (r.head) pr.head = r.head;

  if (r.decision) pr.decision = r.decision;

  if (r.reviews?.length) pr.reviews = r.reviews;

  return pr;
};

/** Both tables' rows as cached, my PRs first; a stack's layers are each a row, as the lists cache them. */
export function prsInput(mine: readonly PrRow[], reviews: readonly PrRow[], viewer: string | undefined): PrsInput {
  const prs = [...mine.map(prOf("mine")), ...reviews.map(prOf("reviews"))];

  return viewer ? { viewer, prs } : { prs };
}

const sha1 = (text: string) => createHash("sha1").update(text).digest("hex");

const byText = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

/** A stable key of the tickets a decorator is given: what a decorator reads off a ticket, in key order, so a re-rank alone reruns nothing. */
export const ticketsKey = (input: TicketsInput): string =>
  sha1(JSON.stringify(input.tickets.map(({ key, title, status, ready, epic, labels }) => ({ key, title, status, ready, epic, labels })).toSorted((a, b) => byText(a.key, b.key))));

/** A stable key of the PRs a decorator is given, in url order: a push, a review, a draft flip or a new title runs it again; a reorder does not. */
export const prsKey = (input: PrsInput): string =>
  sha1(JSON.stringify({ viewer: input.viewer, prs: input.prs.map(({ table, url, title, draft, head, decision, reviews }) => ({ table, url, title, draft, head, decision, reviews })).toSorted((a, b) => byText(`${a.table} ${a.url}`, `${b.table} ${b.url}`)) }));

/** What a decorator reads on stdin: the sidebar's cards, the tickets, the PRs, or a list's rows as a run read them back. */
export type DecoratorStdin = DecorInput | TicketsInput | PrsInput | JsonObject;

/** What the decorators said about one row of a list. */
export interface RowDecor {
  badges: DecorBadge[];
  fields: DecorFields;
}

/** What a list draws from its decorators: each row's decor by row key, and the extra columns, in order. */
export interface ListDecor {
  rows: ReadonlyMap<string, RowDecor>;
  columns: string[];
}

/** Extra columns a list draws at most, however many field names the decorators give. */
export const MAX_FIELD_COLUMNS = 3;

/**
 * Each row's decor from the records of `specs` (in config order): badges added up to `MAX_BADGES`, a field's first value
 * kept. The columns are the field names in the order the decorators first give them, the first `MAX_FIELD_COLUMNS`.
 */
export function listDecor(specs: readonly DecoratorSpec[], records: ReadonlyMap<string, DecorRecord | undefined>): ListDecor {
  const rows = new Map<string, RowDecor>();
  const columns: string[] = [];

  for (const spec of specs) {
    for (const [key, row] of Object.entries(records.get(spec.id)?.rows ?? {})) {
      // no prototype, so a field named `constructor` or `__proto__` is only ever the decorator's own text
      const fields: DecorFields = Object.create(null);
      const decor = rows.get(key) ?? { badges: [], fields };
      decor.badges = [...decor.badges, ...(row.badges ?? [])].slice(0, MAX_BADGES);

      for (const [name, text] of Object.entries(row.fields ?? {})) {
        if (!Object.hasOwn(decor.fields, name)) decor.fields[name] = text;

        if (!columns.includes(name) && columns.length < MAX_FIELD_COLUMNS) columns.push(name);
      }

      rows.set(key, decor);
    }
  }

  return { rows, columns };
}

/** One extra column of a list: its name (the header) and width. */
export interface FieldColumn {
  name: string;
  width: number;
}

/**
 * The extra columns a list draws in `room` columns (what is left after its own columns), each as wide as its name or widest
 * value (at most `MAX_FIELD_COLS`), while the title keeps `minTitle`; the last columns give way first.
 */
export function fieldColumns(decor: ListDecor | undefined, room: number, minTitle: number): FieldColumn[] {
  if (!decor?.columns.length) return [];
  const values = [...decor.rows.values()];
  const cols = decor.columns.map((name) => ({ name, width: Math.min(MAX_FIELD_COLS, Math.max(textWidth(name), ...values.map((v) => textWidth(v.fields[name] ?? "")))) }));

  while (cols.length && cols.reduce((n, c) => n + c.width + 1, 0) > room - minTitle) cols.pop();

  return cols;
}

/** The headers of the extra columns, each fitted and followed by a space; "" with none. */
export const fieldHeader = (cols: readonly FieldColumn[]): string => cols.map((c) => `${fit(c.name, c.width)} `).join("");

/** A row's extra cells, each fitted and followed by a space; "" with no columns. */
export const fieldCells = (cols: readonly FieldColumn[], decor: RowDecor | undefined): string => cols.map((c) => `${fit(decor?.fields[c.name] ?? "", c.width)} `).join("");

/** A row's title cell with its badges after it, `width` columns in all: the title as fitted, the badges kept, the padding. */
export interface TitleCell {
  title: string;
  badges: DecorBadge[];
  pad: string;
}

/** `title` and `badges` fitted to `width`, the badges cut first (`fitWithBadges`); without badges, the title fitted. */
export function titleCell(title: string, badges: readonly DecorBadge[], width: number): TitleCell {
  if (!badges.length) return { title: fit(title, width), badges: [], pad: "" };
  const r = fitWithBadges(title, badges, width);

  return { title: r.text, badges: r.badges, pad: r.pad };
}

/** The whole cell as plain text, for a selected (inverse) or dimmed row. */
export const plainCell = (c: TitleCell): string => `${c.title}${plainBadges(c.badges)}${c.pad}`;

/** What follows the title: each badge in its own colour, then the padding. */
export const paintedTail = (c: TitleCell): string => `${paintedBadges(c.badges)}${c.pad}`;
