import { withCard } from "./helpers/state-card";
import { describe, expect, test } from "bun:test";
import { reviewLine, Section, sortEntries, type Entry } from "../src/sidebar";
import { sortBy, SORT_MODES } from "../src/sort-mode";

const card = (tab: string, over: Partial<Entry> = {}): Entry => withCard({ tab, section: Section.Workspaces, glyph: "●", label: tab, ...over });
const names = (list: readonly { tab: string }[]) => list.map((e) => e.tab);

describe("sort mode", () => {
  test("every mode ends in the name, so ties never reshuffle", () => {
    const same = [{ n: "b" }, { n: "a" }, { n: "c" }];

    for (const mode of SORT_MODES) {
      expect(sortBy(same, mode, (x) => ({ name: x.n, rank: 0, since: undefined })).map((x) => x.n)).toEqual(["a", "b", "c"]);
    }
  });
  test("review environments get their own group, after the workspace groups", () => {
    const list = [card("w", { section: Section.Watching }), card("r", { section: Section.Reviews }), card("a")];
    expect(names(sortEntries(list, "alpha"))).toEqual(["w", "a", "r"]);
  });
  test("names sort naturally", () => {
    expect(names(sortEntries([card("ws10"), card("ws2"), card("ws1")], "alpha"))).toEqual(["ws1", "ws2", "ws10"]);
  });
});

describe("review card line", () => {
  const r = (status: "preparing" | "ready" | "posted") => ({ slug: "acme/app", pr: 7, status, since: "x" });
  const held = { slug: "acme/app", pr: 7, head: "h", at: "t", summary: "", findings: [{ id: 0, severity: "nit" as const, persona: "p", file: "a", line: 1, summary: "s", detail: "", suggestion: "", keep: true }, { id: 1, severity: "nit" as const, persona: "p", file: "b", line: 1, summary: "s", detail: "", suggestion: "", keep: false }] };

  test("says what stage the review is in", () => {
    expect(reviewLine(r("preparing"), undefined)).toBe("review acme/app#7 · preparing");
    expect(reviewLine(r("ready"), held)).toBe("review acme/app#7 · 1/2 held");
    expect(reviewLine(r("ready"), undefined)).toBe("review acme/app#7 · ready");
    expect(reviewLine(r("posted"), held)).toBe("review acme/app#7 · posted");
  });
});

describe("sidebar order", () => {
  const list = [
    card("@root", { section: Section.Orchestration }),
    card("zed", { state: "busy", since: 100 }),
    card("amy", { state: "idle", since: 50 }),
    card("bob", { state: "waiting", since: 300 }),
    card("cat", { fault: "bad cache" }),
    card("dan"),
  ];

  test("orchestration tabs stay first in every mode", () => {
    for (const mode of SORT_MODES) expect(sortEntries(list, mode)[0]!.tab).toBe("@root");
  });
  test("alphabetical", () => {
    expect(names(sortEntries(list, "alpha"))).toEqual(["@root", "zed", "bob", "cat", "amy", "dan"]);
  });
  test("status: working first, then faults and agents that want you, then the stopped", () => {
    expect(names(sortEntries(list, "status"))).toEqual(["@root", "zed", "cat", "bob", "amy", "dan"]);
  });
  test("an entry with an error ranks with the faults", () => {
    expect(names(sortEntries([card("amy"), card("eve", { error: "x" })], "status"))).toEqual(["eve", "amy"]);
  });
  test("input order does not matter and the input is not changed", () => {
    const before = names(list);
    expect(names(sortEntries(list.toReversed(), "status"))).toEqual(names(sortEntries(list, "status")));
    expect(names(list)).toEqual(before);
  });
});

