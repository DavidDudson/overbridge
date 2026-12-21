import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { carrySeenAt, isSilenced, parseMentions, parseStore, type SilenceStore, silencedSince, toggled } from "../src/silence";
import { prBadgeFromCache, prListBadge, workBadgeFromCache } from "../src/my-badges";
import type { WorkRow } from "../src/pm/worklist";
import type { PrRow } from "../src/pr-rows";

const URL_A = "https://github.com/o/r/pull/1";
const URL_B = "https://github.com/o/r/issues/2";
const T0 = "2026-11-10T00:00:00Z";
const T1 = "2026-11-11T00:00:00Z";
const T2 = "2026-11-12T00:00:00Z";

const store = (entries: [string, "silenced" | "unsilenced", string][]): SilenceStore => new Map(entries.map(([url, state, at]) => [url, { state, at }]));

const pr = (over: Partial<PrRow> = {}): PrRow => ({ repo: "o/r", number: 1, title: "Fix", url: URL_A, author: "bob", draft: false, updatedAt: T1, ...over });

const work = (over: Partial<WorkRow> = {}): WorkRow => ({ repo: "r", id: "2", title: "Issue", url: URL_B, status: "todo", labels: [], blockedBy: [], updatedAt: T1, ...over });

/** A list cache as the badge reads it from disk. */
const cacheOf = (rows: readonly (PrRow | WorkRow)[]) => JSON.parse(JSON.stringify({ rows }));

describe("isSilenced", () => {
  test("an item with no entry is loud; a direct review too", () => {
    expect(isSilenced({ url: URL_A }, new Map(), new Map())).toBe(false);
    expect(isSilenced({ url: URL_A, group: "direct", seenAt: T0 }, new Map(), new Map())).toBe(false);
  });

  test("a silenced entry stays silenced until a later mention", () => {
    const s = store([[URL_A, "silenced", T1]]);
    expect(isSilenced({ url: URL_A }, s, new Map())).toBe(true);
    expect(isSilenced({ url: URL_A }, s, new Map([[URL_A, T0]]))).toBe(true);
    expect(isSilenced({ url: URL_A }, s, new Map([[URL_A, T2]]))).toBe(false);
  });

  test("a team review starts silenced from its first sighting", () => {
    const team = { url: URL_A, group: "team" as const, seenAt: T1 };
    expect(silencedSince(team, new Map())).toBe(Date.parse(T1));
    expect(isSilenced(team, new Map(), new Map())).toBe(true);
    expect(isSilenced(team, new Map(), new Map([[URL_A, T0]]))).toBe(true);
    expect(isSilenced(team, new Map(), new Map([[URL_A, T2]]))).toBe(false);
  });

  test("a team review with no seenAt lifts on any mention", () => {
    expect(isSilenced({ url: URL_A, group: "team" }, new Map(), new Map([[URL_A, T0]]))).toBe(false);
  });

  test("the user's unsilence beats the team default", () => {
    expect(isSilenced({ url: URL_A, group: "team", seenAt: T0 }, store([[URL_A, "unsilenced", T1]]), new Map())).toBe(false);
  });

  test("a mention at exactly the silence time keeps it", () => {
    expect(isSilenced({ url: URL_A }, store([[URL_A, "silenced", T1]]), new Map([[URL_A, T1]]))).toBe(true);
  });

  test("an unreadable mention time keeps the silence", () => {
    expect(isSilenced({ url: URL_A }, store([[URL_A, "silenced", T1]]), new Map([[URL_A, "garbage"]]))).toBe(true);
  });
});

describe("toggled", () => {
  test("flips the item and drops entries no tab lists", () => {
    const before = store([[URL_B, "silenced", T0], ["https://github.com/o/r/pull/9", "silenced", T0]]);
    const after = toggled(before, { url: URL_A }, new Map(), T1, new Set([URL_A, URL_B]));
    expect([...after.keys()].sort()).toEqual([URL_A, URL_B].sort());
    expect(after.get(URL_A)).toEqual({ state: "silenced", at: T1 });
    expect(toggled(after, { url: URL_A }, new Map(), T2, new Set([URL_A])).get(URL_A)).toEqual({ state: "unsilenced", at: T2 });
  });

  test("keeps every entry when the lists are not all read yet", () => {
    expect(toggled(store([[URL_B, "silenced", T0]]), { url: URL_A }, new Map(), T1, undefined).get(URL_B)).toEqual({ state: "silenced", at: T0 });
  });

  test("toggling a team review unsilences it", () => {
    expect(toggled(new Map(), { url: URL_A, group: "team", seenAt: T0 }, new Map(), T1, new Set([URL_A])).get(URL_A)?.state).toBe("unsilenced");
  });

  test("re-silencing after a mention silences again from now", () => {
    const s = toggled(store([[URL_A, "silenced", T0]]), { url: URL_A }, new Map([[URL_A, T1]]), T2, new Set([URL_A]));
    expect(s.get(URL_A)).toEqual({ state: "silenced", at: T2 });
    expect(isSilenced({ url: URL_A }, s, new Map([[URL_A, T1]]))).toBe(true);
  });
});

describe("store parsing", () => {
  test("bad entries are skipped", () => {
    const s = parseStore({ items: { [URL_A]: { state: "silenced", at: T1 }, [URL_B]: { state: "loud", at: T1 }, x: 3 } });
    expect([...s.keys()]).toEqual([URL_A]);
    expect(parseStore(null).size).toBe(0);
  });

  test("mentions parse with their error", () => {
    const m = parseMentions({ at: 5, mentions: { [URL_A]: T1, [URL_B]: 7 }, error: "boom" });
    expect(m).toEqual({ at: 5, mentions: new Map([[URL_A, T1]]), error: "boom" });
    expect(parseMentions("nope")).toEqual({ at: 0, mentions: new Map() });
  });
});

describe("carrySeenAt", () => {
  test("keeps the first sighting of a row already listed", () => {
    const rows = carrySeenAt([pr(), pr({ url: URL_B })], [pr({ seenAt: T0 })], T2);
    expect(rows.map((r) => r.seenAt)).toEqual([T0, T2]);
  });
});

describe("badges leave out silenced rows", () => {
  test("PR list badge", () => {
    const silenced = (r: { url: string }) => r.url === URL_A;
    expect(prBadgeFromCache(cacheOf([pr(), pr({ url: URL_B, number: 2 })]), silenced)?.count).toBe(1);
    expect(prBadgeFromCache(cacheOf([pr()]))?.count).toBe(1);
  });

  test("a team review leaves the badge by the real rule", () => {
    const rows = cacheOf([pr({ group: "team", seenAt: T0 }), pr({ url: URL_B, number: 2, group: "direct", seenAt: T0 })]);
    expect(prBadgeFromCache(rows, (r) => isSilenced(r, new Map(), new Map()))?.count).toBe(1);
  });

  test("work badge", () => {
    expect(workBadgeFromCache(cacheOf([work(), work({ id: "3", url: "https://github.com/o/r/issues/3" })]), (r) => r.url === URL_B)?.count).toBe(1);
  });
});

describe("on disk", () => {
  let tmp: string;
  const savedRoot = process.env.OVERBRIDGE_ROOT;

  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "overbridge-silence-"));
    process.env.OVERBRIDGE_ROOT = tmp;
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
    writeFileSync(join(tmp, ".overbridge", "prlist-reviews.json"), JSON.stringify({ at: 1, rows: [pr({ group: "team", seenAt: T0 })] }));
    writeFileSync(join(tmp, ".overbridge", "worklist.json"), JSON.stringify({ at: 1, rows: [work()], notes: [] }));
  });

  afterEach(() => {
    if (savedRoot === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = savedRoot;
    rmSync(tmp, { recursive: true, force: true });
  });

  test("the reviews badge leaves out the team review on disk", () => {
    expect(prListBadge("reviews")?.count).toBe(0);
  });

});

