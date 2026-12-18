/** The workspace state card the server builds (`ob view sidebar`): its lane, glyph and colours for the sidebar, and a bounded feed that keeps the cards fresh. */
import { ICON } from "./icons";
import { isJsonObject } from "./json";
import { obView } from "./gui-views-run";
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
export interface StatePending {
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
}

const isLine = (value: unknown): value is StateLine =>
  // oxlint-disable-next-line anti-slop/no-runtime-typeof -- validating a JSON payload field by field
  isJsonObject(value) && ["key", "class", "glyph", "color", "text"].every((field) => typeof value[field] === "string");

const isCard = (value: unknown): value is StateCard =>
  isJsonObject(value) && isLine(value.headline) && Array.isArray(value.chips) && value.chips.every(isLine) && Array.isArray(value.pending);

/** The cards of a `sidebar` view body, by workspace; a row with no card, or a malformed one, has none. */
// oxlint-disable-next-line anti-slop/no-unknown-parameters -- the body is the raw view JSON, validated row by row below
export function cardsFrom(body: unknown): Map<string, StateCard> {
  const cards = new Map<string, StateCard>();
  const rows = isJsonObject(body) && Array.isArray(body.workspaces) ? body.workspaces : [];

  for (const row of rows) {
    // oxlint-disable-next-line anti-slop/no-runtime-typeof -- row comes from raw JSON
    if (isJsonObject(row) && typeof row.ws === "string" && isCard(row.state)) cards.set(row.ws, row.state);
  }

  return cards;
}

/** The glyph a card line names; a name the icon table lacks draws as the unknown glyph. */
// SAFETY: the icon table is a string-valued record; the lookup falls back when the name is absent.
export const glyphOf = (line: Pick<StateLine, "glyph">): string => (ICON as Record<string, string>)[line.glyph] ?? ICON.Unknown;

/** The colour a card line names; a name the palette lacks draws grey. */
// SAFETY: `in COLORS` has just established that the name is a palette key.
export const colorOf = (line: Pick<StateLine, "color">): Color => (line.color in COLORS ? (line.color as Color) : "grey");

/** The class of a card's headline. */
export const CardClass = { Pending: "pending", Failure: "failure", Running: "running", Waiting: "waiting", Rest: "rest" } as const;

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
