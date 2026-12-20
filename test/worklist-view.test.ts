import { describe, expect, test } from "bun:test";
import { rank, type WorkRow } from "../src/pm/worklist";
import { openItem, pickRepo, refreshInChild, renderWorklist, repoPrompt } from "../src/worklist-run";
import { textWidth } from "../src/term";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const row = (id: string, o: Partial<WorkRow> = {}): WorkRow => ({
  repo: "ob",
  id,
  title: `title ${id}`,
  url: `u${id}`,
  status: "todo",
  labels: [],
  blockedBy: [],
  updatedAt: `2026-01-0${id}T00:00:00Z`,
  ...o,
});

describe("renderWorklist", () => {
  const list = rank([row("1", { labels: ["p0"] }), row("2", { blockedBy: ["ob#1"] }), row("3", { status: "in-progress" })]);

  test("the root config's bindings follow the pane's own keys in the legend", () => {
    const legend = (bound?: string) => renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 200, message: "", notes: [], filter: "", now: Date.now(), silenced: new Set(), bound }).map(strip).at(-2) ?? "";
    expect(legend("T ticket sync")).toContain("q quit   T ticket sync");
    expect(legend()).not.toContain("ticket sync");
  });

  test("rows fit the width and the height", () => {
    const rows = renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 60 });
    expect(rows).toHaveLength(12);
    expect(rows.every((r) => textWidth(strip(r)) <= 60)).toBe(true);
  });

  test("lists items in rank order with readiness, and explains the selected one", () => {
    const rows = renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 70 }).map(strip);
    expect(rows[2]).toMatch(/1\s+yes\s+s1\s+ob#1\s+title 1/);
    expect(rows[3]).toMatch(/2\s+no\s+s1\s+ob#2/);
    expect(rows.find((r) => r.includes("why:"))).toContain("ready, priority p0, unblocks 1");
  });

  test("says so when nothing is assigned", () => {
    expect(renderWorklist([], { selected: 0, offset: 0, height: 12, width: 60 }).map(strip).join("\n")).toContain("nothing assigned to you");
  });

  test("shows each item's epic: its title, else its key", () => {
    const rows = renderWorklist(rank([row("1", { epic: "ENG-9", epicTitle: "Dark mode" }), row("2", { epic: "ENG-8" }), row("3")]), { selected: 0, offset: 0, height: 12, width: 100 }).map(strip);
    expect(rows[1]).toMatch(/item\s+epic\s+title/);
    expect(rows[2]).toMatch(/ob#1\s+Dark mode\s+title 1/);
    expect(rows[3]).toMatch(/ob#2\s+ENG-8\s+title 2/);
    expect(rows[4]).toMatch(/ob#3\s+title 3/);
    expect(rows.join("\n")).toContain("o open");
    expect(renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 70 }).map(strip)[1]).not.toContain("epic");
    const withEpic = rank([row("1", { epic: "ENG-9", epicTitle: "Dark mode" })]);
    expect(renderWorklist(withEpic, { selected: 0, offset: 0, height: 12, width: 60 }).map(strip)[2]).toMatch(/ob#1\s+title 1/);
    expect(renderWorklist(withEpic, { selected: 0, offset: 0, height: 12, width: 84 }).map(strip)[2]).toMatch(/Dark mode\s+title 1/);
  });

  test("o opens the item's link, or says why it can't", () => {
    const opened: string[] = [];
    expect(openItem({ key: "ENG-1", url: "https://x/browse/ENG-1" }, (u) => opened.push(u))).toBe("");
    expect(opened).toEqual(["https://x/browse/ENG-1"]);
    expect(openItem({ key: "ENG-2", url: "" }, (u) => opened.push(u))).toContain("ENG-2 has no link");
    expect(opened).toHaveLength(1);
  });

  test("scrolls with the offset", () => {
    const rows = renderWorklist(list, { selected: 2, offset: 1, height: 8, width: 70 }).map(strip);
    expect(rows.join("\n")).toContain("ob#2");
    expect(rows.join("\n")).not.toContain("title 1");
  });
});

describe("repo picker", () => {
  test("digits pick one of the offered repos, anything else does not", () => {
    expect(pickRepo("2", ["web", "api"])).toBe("api");
    expect(pickRepo("3", ["web", "api"])).toBeUndefined();
    expect(pickRepo("0", ["web"])).toBeUndefined();
    expect(pickRepo("s", ["web"])).toBeUndefined();
  });

  test("the prompt numbers the repos", () => {
    expect(repoPrompt("ABC-1", ["web", "api"])).toBe("start ABC-1 in: 1 web  2 api   esc cancel");
  });
});

describe("refreshInChild", () => {
  test("runs `worklist refresh` under the self command and reports success", async () => {
    const calls: string[][] = [];

    const result = await refreshInChild(async (cmd) => {
      calls.push(cmd);

      return { code: 0, stderr: "worklist: 3 open item(s)\n" };
    }, ["ob"]);

    expect(calls).toEqual([["ob", "worklist", "refresh"]]);
    expect(result).toEqual({ ok: true, error: "" });
  });

  test("a failing child reports its first stderr line, or its exit code when it printed nothing", async () => {
    expect(await refreshInChild(async () => ({ code: 1, stderr: "\noverbridge: config.yml: bad key\nmore\n" }), ["ob"])).toEqual({ ok: false, error: "overbridge: config.yml: bad key" });
    expect(await refreshInChild(async () => ({ code: 137, stderr: "" }), ["ob"])).toEqual({ ok: false, error: "worklist refresh exited with code 137" });
  });
});

describe("last good cache", () => {
  test("the panel shows the error and says the list is the last good one", () => {
    const text = renderWorklist(rank([row("1")]), { selected: 0, offset: 0, height: 12, width: 100, message: "", notes: ["a: API rate limit exceeded"] }).map(strip).join("\n");
    expect(text).toContain("error: a: API rate limit exceeded");
    expect(text).toContain("last good list");
  });
});
