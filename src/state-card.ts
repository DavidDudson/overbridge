/** The workspace state card the server builds (`ob view sidebar`): its lane, glyph and colours for the sidebar, and a bounded feed that keeps the cards fresh. */
import { ICON } from "./icons";
import { isJsonObject, isJsonString, type JsonValue } from "./json";
import { obView } from "./gui-views-run";
import { type BarCell, type Cell, type Progress, STAGES, type Stage } from "./progress";
import { COLORS, type Color } from "./term";

/** One line of a card: a headline or a chip. */
export interface StateLine {
  key: string;
  class: string;
  glyph: string;
  color: string;
  text: string;
}

/** One kind of thing waiting on the user. */
interface StatePending {
  kind: string;
  count: number;
  since: number;
  detail?: string;
}

/** What a card says of a workspace: the one headline, the other active regions as chips, and what waits on the user. */
export interface StateCard {
  headline: StateLine;
  chips: StateLine[];
  pending: StatePending[];
  /** The 16-stage bar the machine drew from the PR, the checks and the reviews; absent from a server that predates it. */
  progress?: StateProgress;
}

/** The bar as the server sends it: one cell name per stage in lifecycle order, the stage it is at, its words and its drawn cells. */
export interface StateProgress {
  cells: string[];
  current: string;
  mergeable: boolean;
  closed: boolean;
  text: string;
  bar: { glyph: string; color: string }[];
}

/* oxlint-disable anti-slop/no-runtime-typeof, anti-slop/require-safety-comment-for-type-assertion -- validating a JSON payload field by field; the casts are guarded by the includes check */
const isProgress = (value: unknown): value is StateProgress =>
  isJsonObject(value) &&
  Array.isArray(value.cells) && value.cells.length === STAGES.length && value.cells.every((cell) => typeof cell === "string") &&
  typeof value.current === "string" && STAGES.includes(value.current as Stage) &&
  typeof value.mergeable === "boolean" && typeof value.closed === "boolean" && typeof value.text === "string" &&
  Array.isArray(value.bar) && value.bar.every((cell) => isJsonObject(cell) && typeof cell.glyph === "string" && typeof cell.color === "string");
/* oxlint-enable anti-slop/no-runtime-typeof, anti-slop/require-safety-comment-for-type-assertion */

/** The progress a card carries, as the sidebar's `Progress`; none when the server sent none. */
export function progressOfCard(card: Pick<StateCard, "progress">): Progress | undefined {
  const sent = card.progress;

  if (!sent) return undefined;
  // SAFETY: `isProgress` checked one cell name per stage and a known current stage
  const cells = Object.fromEntries(STAGES.map((stage, index) => [stage, sent.cells[index]])) as Record<Stage, Cell>;
  const bar: BarCell[] = sent.bar.map((cell) => ({ glyph: cell.glyph, color: colorOf(cell) }));

  // SAFETY: `isProgress` checked `current` is one of `STAGES`
  return { cells, current: sent.current as Stage, mergeable: sent.mergeable, closed: sent.closed, text: sent.text, bar };
}

const isLine = (value: unknown): value is StateLine =>
  isJsonObject(value) && ["key", "class", "glyph", "color", "text"].every((field) => isJsonString(value[field]));

const isCard = (value: unknown): value is StateCard =>
  isJsonObject(value) && isLine(value.headline) && Array.isArray(value.chips) && value.chips.every(isLine) && Array.isArray(value.pending);

/** `card` without a progress block this build cannot read, so an unusable bar never costs a workspace its headline and chips. */
const withValidProgress = (card: StateCard): StateCard => {
  if (card.progress === undefined || isProgress(card.progress)) return card;
  const { progress: _unreadable, ...rest } = card;

  return rest;
};

/** A `sidebar` view body: the parsed JSON, or its rows with their cards already typed. */
type SidebarBody = JsonValue | { workspaces: readonly { ws: string; state?: StateCard | JsonValue }[] };

/** The cards of a `sidebar` view body, by workspace; a row with no card, or a malformed one, has none. */
export function cardsFrom(body: SidebarBody): Map<string, StateCard> {
  const cards = new Map<string, StateCard>();
  const rows = isJsonObject(body) && Array.isArray(body.workspaces) ? body.workspaces : [];

  for (const row of rows) {
    if (isJsonObject(row) && isJsonString(row.ws) && isCard(row.state)) cards.set(row.ws, withValidProgress(row.state));
  }

  return cards;
}

/** The glyph a card line names; a name the icon table lacks draws as the unknown glyph. */
// SAFETY: the icon table is a string-keyed record; a glyph name the server sends may be absent from it, which `??` covers
export const glyphOf = (line: Pick<StateLine, "glyph">): string => (ICON as Record<string, string>)[line.glyph] ?? ICON.Unknown;

/** The colour a card line names; a name the palette lacks draws grey. */
// SAFETY: `line.color in COLORS` just checked that the name is a palette key
export const colorOf = (line: Pick<StateLine, "color">): Color => (line.color in COLORS ? (line.color as Color) : "grey");

/** The class of a card's headline. */
const CardClass = { Pending: "pending", Failure: "failure", Running: "running", Waiting: "waiting", Rest: "rest" } as const;

/** What the sidebar groups a card under. */
export const CardLane = { NeedsYou: "needs-you", Checking: "checking", Waiting: "waiting", Watching: "watching", Working: "working", Stopped: "stopped" } as const;

export type CardLane = (typeof CardLane)[keyof typeof CardLane];

/** The group a card sits in: what waits on you or fails with no one on it first, then its local check, then the waits, then the rest. */
export function cardLane(card: StateCard): CardLane {
  const { key, class: kind } = card.headline;

  if (kind === CardClass.Pending || kind === CardClass.Failure) return CardLane.NeedsYou;

  if (key === "run.check") return CardLane.Checking;

  if (key === "wait.check") return CardLane.Waiting;

  if (kind === CardClass.Running) return CardLane.Working;

  if (kind === CardClass.Waiting) return CardLane.Watching;

  return key === "rest.watching" || key === "rest.merged" ? CardLane.Watching : CardLane.Stopped;
}

/** How often the feed reads the cards while nothing wakes it. */
const FEED_MS = 3_000;

/** Reads the cards, injected so a test needs no `ob` binary. */
export type CardReader = () => Promise<Map<string, StateCard>>;

/** The real reader: `ob view sidebar`, bounded by the query timeout. */
export const readCards: CardReader = async () => {
  const reply = await obView("sidebar");

  return reply.status === 200 ? cardsFrom(reply.body) : new Map();
};

/**
 * The cards, kept fresh in the background so a poll never waits on a child. One read runs at a time; a failed read keeps the
 * last cards and is reported once per change of message through `onFault`.
 */
export class CardFeed {
  private cards = new Map<string, StateCard>();
  private timer: ReturnType<typeof setInterval> | undefined;
  private busy = false;
  private lastFault: string | undefined;

  constructor(
    private readonly read: CardReader,
    private readonly onChange: () => void,
    private readonly onFault: (message: string) => void,
  ) {}

  /** The cards read so far. */
  current(): ReadonlyMap<string, StateCard> {
    return this.cards;
  }

  start(): void {
    void this.refresh();
    this.timer = setInterval(() => void this.refresh(), FEED_MS);
  }

  stop(): void {
    clearInterval(this.timer);
  }

  /** Read once, unless a read is already running; tells `onChange` when the cards differ from the last read. */
  async refresh(): Promise<void> {
    if (this.busy) return;
    this.busy = true;

    try {
      const next = await this.read();

      this.lastFault = undefined;

      if (JSON.stringify([...next]) !== JSON.stringify([...this.cards])) {
        this.cards = next;
        this.onChange();
      }
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);

      if (message !== this.lastFault) this.onFault(message);
      this.lastFault = message;
    } finally {
      this.busy = false;
    }
  }
}
