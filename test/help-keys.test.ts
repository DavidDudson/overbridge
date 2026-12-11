import { describe, expect, test } from "bun:test";
import { helpGroups, SIDEBAR_GROUPS } from "../src/help-keys";
import { Keyset, legendEntries, legendOf } from "../src/keys";
import { ORCHESTRATION_TABS } from "../src/orchestration";
import { ACTION_KEY, WATCH_KEY } from "../src/pr-stage";
import * as keys from "../src/sidebar-keys";

const listed = (tab?: string) => helpGroups(tab).flatMap((g) => g.entries.map((e) => e.key));

describe("help keys", () => {
  test("every sidebar key constant is listed, so a rebound key moves the help with it", () => {
    const own = [keys.PERF_KEY, keys.ARTIFACTS_KEY, keys.LAYOUT_KEY, keys.FREEZE_KEY, keys.SORT_KEY, keys.FOCUS_KEY, keys.NEW_KEY, keys.NEXT_KEY, keys.HELP_KEY, keys.REVIEW_KEY];
    const all = SIDEBAR_GROUPS.flatMap((g) => g.entries.map((e) => e.key));

    for (const k of own) expect(all).toContain(k);
    expect(all).toContain(`${keys.KILL_KEY} ${keys.KILL_KEY}`);
  });

  test("no pane lists the help key as its own", () => {
    for (const tab of ["w1", "@work", "@prs", "@requests", "@perf", "@explore"]) {
      const own = helpGroups(tab).filter((g) => !SIDEBAR_GROUPS.some((s) => s.title === g.title));

      for (const g of own) expect(g.entries.map((x) => x.key)).not.toContain(keys.HELP_KEY);
    }
  });

  test("legendOf keeps its printed text, and legendEntries are its items", () => {
    expect(legendOf(Keyset.explore, { enter: "open" })).toBe("j/k move   g/G ends   ⏎ open   q quit");
    expect(legendEntries(Keyset.explore, { enter: "open" })[2]).toEqual({ key: "⏎", word: "open" });
  });

  test("a workspace tab lists the sidebar's keys first", () => {
    expect(helpGroups("w1")[0]!.title).toBe("Navigate");
  });

  test("an orchestration tab lists its own pane first, with its sub-views right after", () => {
    expect(helpGroups("@prs")[0]!.title).toBe("Pull Requests");
    expect(helpGroups("@perf").slice(0, 2).map((g) => g.title)).toEqual(["Stats", "Stats · checks"]);
    expect(helpGroups("@work").slice(0, 2).map((g) => g.title)).toEqual(["Tickets", "Tickets · frozen"]);
  });

  test("every pane of an orchestration tab has a group, whichever tab is shown", () => {
    const titles = helpGroups("w1").map((g) => g.title);

    for (const t of ORCHESTRATION_TABS.filter((x) => x.pane)) expect(titles).toContain(t.pane === "perf" ? "Stats" : t.label);
  });

  test("the pull request pane lists its action and watch keys from the constants", () => {
    const prs = helpGroups("@prs")[0]!.entries.map((e) => e.key);

    for (const a of Object.values(ACTION_KEY)) expect(prs).toContain(a.key);
    expect(prs).toContain(WATCH_KEY.toggle);
    expect(prs).toContain(WATCH_KEY.wake);
  });

  test("no group is empty and no key is listed twice within one group", () => {
    for (const g of helpGroups("@prs")) {
      expect(g.entries.length).toBeGreaterThan(0);
      const ks = g.entries.map((e) => e.key);
      expect(new Set(ks).size).toBe(ks.length);
    }

    expect(listed("@prs").length).toBeGreaterThan(20);
  });
});
