import { describe, expect, test } from "bun:test";
import { CardFeed, type StateCard, type StateLine, type StateProgress, cardLane, cardsFrom, colorOf, glyphOf, progressOfCard } from "../src/state-card";
import { ICON } from "../src/icons";
import { type Entry, entryLines, Lane, laneOf, Section, wantsYou } from "../src/sidebar";

const line = (key: string, text = key, over: Partial<StateLine> = {}): StateLine => ({ key, class: key.split(".")[0] ?? "rest", glyph: "Hand", color: "yellow", text, ...over });
const classed = (key: string, kind: string): StateLine => line(key, key, { class: kind });
const cardOf = (headline: StateLine, chips: StateLine[] = []): StateCard => ({ headline, chips, pending: [] });
const entry = (over: Partial<Entry> = {}): Entry => ({ tab: "a", section: Section.Workspaces, glyph: "●", label: "a", ...over });
const plain = (rows: string[]) => rows.map((row) => row.replace(/\x1b\[[0-9;]*m/g, ""));

describe("the lane of a card", () => {
  test.each([
    ["pending.plan", "pending", "needs-you"],
    ["failure.ci", "failure", "needs-you"],
    ["run.check", "running", "checking"],
    ["wait.check", "waiting", "waiting"],
    ["run.working", "running", "working"],
    ["fixing.ci", "running", "working"],
    ["wait.reviewer", "waiting", "watching"],
    ["rest.watching", "rest", "watching"],
    ["rest.merged", "rest", "watching"],
    ["rest.idle", "rest", "stopped"],
  ] as const)("%s headlines the %s lane %s", (key, kind, lane) => {
    expect(cardLane(cardOf(classed(key, kind)))).toBe(lane);
  });

  test("a card drives the sidebar's group and what wants you, and a flagged or local-review card keeps its own", () => {
    const pending = cardOf(classed("pending.comments", "pending"));
    const running = cardOf(classed("run.working", "running"));

    expect(laneOf(entry({ state: "busy", card: pending }))).toBe(Lane.NeedsYou);
    expect(wantsYou(entry({ state: "busy", card: pending }))).toBe(true);
    expect(laneOf(entry({ state: "waiting", card: running }))).toBe(Lane.Working);
    expect(wantsYou(entry({ state: "waiting", card: running }))).toBe(false);
    expect(laneOf(entry({ card: running, fault: "bad record" }))).toBe(Lane.NeedsYou);
    expect(laneOf(entry({ card: running, section: Section.LocalReview, state: "done" }))).toBe(Lane.LocalReview);
  });

  test("a card's status line reads its headline then its chips", () => {
    const shown = cardOf(classed("wait.check", "waiting"), [classed("rest.watching", "rest")]);
    const rows = plain(entryLines(entry({ card: { ...shown, headline: { ...shown.headline, text: "check queued · 2nd" }, chips: [{ ...shown.chips[0]!, text: "watching" }] } }), 0, false, 60));

    expect(rows.join("\n")).toContain("check queued · 2nd · watching");
  });
});

describe("reading the cards", () => {
  test("a sidebar body gives a card per workspace that has a well-formed one", () => {
    const good = cardOf(line("pending.plan", "plan to approve"));
    const body = { workspaces: [{ ws: "a", state: good }, { ws: "b" }, { ws: "c", state: { headline: { key: 1 } } }] };

    expect([...cardsFrom(body)]).toEqual([["a", good]]);
    expect([...cardsFrom("nope")]).toEqual([]);
  });

  test("a glyph name is an icon and an unknown one is the unknown glyph; an unknown colour is grey", () => {
    expect(glyphOf({ glyph: "Hand" })).toBe(ICON.Hand);
    expect(glyphOf({ glyph: "Nope" })).toBe(ICON.Unknown);
    expect(colorOf({ color: "cyan" })).toBe("cyan");
    expect(colorOf({ color: "mauve" })).toBe("grey");
  });
});

describe("the card feed", () => {
  test("tells its owner only when the cards change, and keeps the last cards after a failed read", async () => {
    const first = new Map([["a", cardOf(line("rest.idle", "agent idle"))]]);
    const reads: (Map<string, StateCard> | Error)[] = [first, new Map(first), new Error("ob is down"), new Error("ob is down")];
    const faults: string[] = [];
    let changes = 0;

    const feed = new CardFeed(
      async () => {
        const next = reads.shift()!;

        if (next instanceof Error) throw next;

        return next;
      },
      () => changes++,
      (message) => faults.push(message),
    );

    await feed.refresh();
    await feed.refresh();
    await feed.refresh();
    await feed.refresh();

    expect({ changes, faults, kept: [...feed.current().keys()] }).toEqual({ changes: 1, faults: ["ob is down"], kept: ["a"] });
  });
});

describe("the progress a card carries", () => {
  const cells = ["done", "done", "done", "failed", "done", ...Array<string>(11).fill("pending")];
  const bar = [{ glyph: "■", color: "green" }, { glyph: "│", color: "grey" }, { glyph: "■", color: "red" }];
  const sent = { cells, current: "check-fix", mergeable: false, closed: false, text: "check fixes", bar };

  test("reads as the sidebar's progress, one cell per stage in order", () => {
    const progress = progressOfCard({ progress: sent });

    expect([progress?.current, progress?.cells.plan, progress?.cells["check-fix"], progress?.cells.merged, progress?.text]).toEqual(["check-fix", "done", "failed", "pending", "check fixes"]);
    expect(progress?.bar).toEqual([{ glyph: "■", color: "green" }, { glyph: "│", color: "grey" }, { glyph: "■", color: "red" }]);
  });

  test("a card from a server that predates it has none, and a malformed one is not a card", () => {
    expect(progressOfCard({})).toBeUndefined();
    const body = (progress: StateProgress) => ({ workspaces: [{ ws: "a", state: { headline: line("rest.idle"), chips: [], pending: [], progress } }] });

    expect(cardsFrom(body(sent)).has("a")).toBe(true);
    expect(cardsFrom(body({ ...sent, cells: ["done"] })).get("a")?.progress).toBeUndefined();
    expect(cardsFrom(body({ ...sent, current: "nope" })).get("a")?.headline.key).toBe("rest.idle");
  });
});
