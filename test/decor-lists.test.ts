import { describe, expect, test } from "bun:test";
import { fieldColumns, listDecor, MAX_FIELD_COLUMNS, prsInput, prsKey, ticketsInput, ticketsKey, titleCell, type ListDecor } from "../src/decor-lists";
import type { DecorRecord } from "../src/decorators";
import { decorSignature, listDecorateReader } from "../src/decorators-run";
import { rank, type WorkRow } from "../src/pm/worklist";
import type { PrRow } from "../src/pr-rows";
import type { DecoratorSpec } from "../src/project-config";
import { prsView } from "../src/prs-view";
import { type Node, reviewsOf } from "../src/review-batch";
import { reviewsView } from "../src/reviews-view";
import { textWidth } from "../src/term";
import { renderWorklist } from "../src/worklist-run";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const spec = (id: string, lists?: DecoratorSpec["lists"]): DecoratorSpec => {
  const s: DecoratorSpec = { id, run: "true", timeoutSeconds: 10, refreshSeconds: 60 };

  if (lists) s.lists = lists;

  return s;
};

const work = (id: string, o: Partial<WorkRow> = {}): WorkRow => ({ repo: "ob", id, title: `title ${id}`, url: `u${id}`, status: "todo", labels: [], blockedBy: [], updatedAt: "2026-01-01T00:00:00Z", ...o });

const pr = (n: number, o: Partial<PrRow> = {}): PrRow => ({ repo: "o/r", number: n, title: `PR ${n}`, url: `https://github.com/o/r/pull/${n}`, author: "dev", draft: false, updatedAt: "2026-12-01T00:00:00Z", ci: "success", ...o });

const record = (rows: DecorRecord["rows"], error?: string): DecorRecord => (error ? { key: "k", at: 1, rows, error } : { key: "k", at: 1, rows });

describe("the rows a decorator is given", () => {
  test("Tickets: each ranked ticket by its key, with what a decorator reads off it, never its rank", () => {
    const [t] = ticketsInput(rank([work("ENG-1", { epic: "ENG-9", epicTitle: "Epic", type: "Story", labels: ["fe"] })])).tickets;
    expect(t).toEqual({ key: "ENG-1", id: "ENG-1", title: "title ENG-1", status: "todo", ready: true, repo: "ob", url: "uENG-1", type: "Story", labels: ["fe"], epic: "ENG-9", epicTitle: "Epic" });
  });

  test("Pull Requests: both tables, mine first, the reviews with the commit each reviewed, and the viewer when known", () => {
    const reviews = [{ author: "me", state: "APPROVED", submittedAt: "2026-12-01T00:00:00Z", commit: "c1" }];
    const input = prsInput([pr(1, { head: "h1" })], [pr(2, { head: "h2", decision: "REVIEW_REQUIRED", reviews })], "me");
    expect(input).toEqual({
      viewer: "me",
      prs: [
        { table: "mine", repo: "o/r", number: 1, url: "https://github.com/o/r/pull/1", title: "PR 1", author: "dev", draft: false, head: "h1" },
        { table: "reviews", repo: "o/r", number: 2, url: "https://github.com/o/r/pull/2", title: "PR 2", author: "dev", draft: false, head: "h2", decision: "REVIEW_REQUIRED", reviews },
      ],
    });
    expect(prsInput([], [], undefined)).toEqual({ prs: [] });
  });

  test("a push or a review changes the key; a new rank or age does not", () => {
    const one = prsInput([], [pr(2, { head: "h2" })], "me");
    expect(prsKey(prsInput([], [pr(2, { head: "h2", updatedAt: "2027-01-01T00:00:00Z" })], "me"))).toBe(prsKey(one));
    expect(prsKey(prsInput([], [pr(2, { head: "h3" })], "me"))).not.toBe(prsKey(one));
    expect(prsKey(prsInput([], [pr(2, { head: "h2", reviews: [{ author: "me", state: "COMMENTED", commit: "h2" }] })], "me"))).not.toBe(prsKey(one));
    const tickets = ticketsKey(ticketsInput(rank([work("ENG-1"), work("ENG-2")])));
    // a newer update re-ranks the two, which is no reason to run again
    expect(ticketsKey(ticketsInput(rank([work("ENG-1", { updatedAt: "2027-01-01T00:00:00Z" }), work("ENG-2")])))).toBe(tickets);
    expect(prsKey(prsInput([], [pr(3), pr(2, { head: "h2" })], "me"))).toBe(prsKey(prsInput([], [pr(2, { head: "h2" }), pr(3)], "me")));
    expect(ticketsKey(ticketsInput(rank([work("ENG-1", { title: "renamed" }), work("ENG-2")])))).not.toBe(tickets);
  });

  test("reviewsOf keeps each latest review with its commit, and skips a node that is not an object", () => {
    // SAFETY: GitHub answers a ghost reviewer's review as null, which the Node type does not admit; reviewsOf must skip it.
    const node: Node = {
      number: 2,
      title: "t",
      url: "u",
      isDraft: false,
      updatedAt: "t",
      repository: { nameWithOwner: "o/r" },
      latestReviews: { nodes: [{ author: { login: "me" }, state: "APPROVED", submittedAt: "t", url: "u", commit: { oid: "c1" } }, null, { state: "COMMENTED", commit: null }] as NonNullable<Node["latestReviews"]>["nodes"] },
    };

    expect(reviewsOf(node)).toEqual([{ author: "me", state: "APPROVED", submittedAt: "t", commit: "c1" }, { author: "", state: "COMMENTED" }]);
  });
});

describe("listDecor", () => {
  test("badges add up in config order to four; a field's first value wins; columns in the order first given, three at most", () => {
    const records = new Map([
      ["a", record({ "ENG-1": { badges: [{ text: "a1" }, { text: "a2" }, { text: "a3" }], fields: { pr: "#1", size: "3" } } })],
      ["b", record({ "ENG-1": { badges: [{ text: "b1" }, { text: "b2" }], fields: { pr: "#9", owner: "me", qa: "yes" } }, "ENG-2": { fields: { late: "x" } } })],
    ]);

    const decor = listDecor([spec("a", ["tickets"]), spec("b", ["tickets"])], records);
    expect(decor.rows.get("ENG-1")).toEqual({ badges: [{ text: "a1" }, { text: "a2" }, { text: "a3" }, { text: "b1" }], fields: { pr: "#1", size: "3", owner: "me", qa: "yes" } });
    expect(decor.columns).toEqual(["pr", "size", "owner"]);
    expect(decor.columns).toHaveLength(MAX_FIELD_COLUMNS);
  });

  test("a field named like an Object member is the decorator's own text, and the list still draws", () => {
    const records = new Map([["a", record({ "ENG-1": { fields: { constructor: "c", toString: "t", ["__proto__"]: "p" } }, "ENG-2": { badges: [{ text: "x" }] } })]]);
    const decor = listDecor([spec("a", ["tickets"])], records);
    expect(decor.columns).toEqual(["constructor", "toString", "__proto__"]);
    expect({ ...decor.rows.get("ENG-1")!.fields }).toEqual({ constructor: "c", toString: "t", ["__proto__"]: "p" });
    // ENG-2 has none of them: its cells are blank, never an inherited function
    expect(fieldColumns(decor, 120, 20).map((c) => c.width)).toEqual([11, 8, 9]);
    const out = renderWorklist(rank([work("ENG-1"), work("ENG-2")]), { selected: 0, offset: 0, height: 12, width: 120, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", decor }).map(strip);
    expect(out[2]).toMatch(/ENG-1\s+c\s+t\s+p\s+title ENG-1/);
  });

  test("a column is as wide as its name or widest value, and the last ones give way to the title", () => {
    const decor: ListDecor = { rows: new Map([["k", { badges: [], fields: { pr: "#4353", stage: "in review now" } }]]), columns: ["pr", "stage"] };
    expect(fieldColumns(decor, 60, 20)).toEqual([
      { name: "pr", width: 5 },
      { name: "stage", width: 13 },
    ]);
    expect(fieldColumns(decor, 30, 20)).toEqual([{ name: "pr", width: 5 }]);
    expect(fieldColumns(undefined, 60, 20)).toEqual([]);
  });

  test("a title cell keeps its badges after the title and cuts them first", () => {
    const cell = titleCell("a long title", [{ text: "⟳ re-review", color: "yellow" }], 30);
    expect(cell.title).toBe("a long title");
    expect(cell.badges).toEqual([{ text: "⟳ re-review", color: "yellow" }]);
    expect(textWidth(cell.title) + 1 + textWidth(cell.badges[0]!.text) + cell.pad.length).toBe(30);
    expect(titleCell("plain", [], 10)).toEqual({ title: "plain     ", badges: [], pad: "" });
  });
});

describe("the lists drawn with decorations", () => {
  const tickets = rank([work("ENG-1"), work("ENG-2")]);
  const ticketDecor: ListDecor = { rows: new Map([["ENG-1", { badges: [{ text: "⚑ blocked", color: "red" }], fields: { pr: "#4353" } }]]), columns: ["pr"] };

  test("Tickets: a column before the title, its value on the row, and the badge after the title", () => {
    const out = renderWorklist(tickets, { selected: 1, offset: 0, height: 12, width: 120, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", decor: ticketDecor }).map(strip);
    expect(out[1]).toMatch(/item\s+pr\s+title/);
    expect(out[2]).toMatch(/ENG-1\s+#4353 title ENG-1 ⚑ blocked/);
    expect(out[3]).toMatch(/ENG-2\s+ {5} title ENG-2/);
    expect(new Set(out.map((l) => textWidth(l))).size).toBe(1);
  });

  test("Tickets: a sorted list keeps its sort mark and title with a decorator's column beside it", () => {
    const out = renderWorklist(tickets, { selected: 0, offset: 0, height: 12, width: 120, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", sort: { column: "title", desc: true }, decor: ticketDecor }).map(strip);
    expect(out[0]).toContain("Tickets · ");
    expect(out[1]).toMatch(/item\s+pr\s+title▼/);
    expect(new Set(out.map((l) => textWidth(l))).size).toBe(1);
  });

  test("Tickets: with no decorations, the list is exactly today's", () => {
    const empty: ListDecor = { rows: new Map(), columns: [] };
    expect(renderWorklist(tickets, { selected: 0, offset: 0, height: 12, width: 120, message: "", notes: [], filter: "", now: 0, silenced: new Set(), bound: "", decor: empty })).toEqual(renderWorklist(tickets, { selected: 0, offset: 0, height: 12, width: 120, message: "", notes: [], filter: "", now: 0 }));
  });

  const reviewsDecor: ListDecor = { rows: new Map([["https://github.com/o/r/pull/2", { badges: [{ text: "⟳ re-review", color: "yellow" }], fields: { mine: "c1" } }]]), columns: ["mine"] };
  const ui = { selected: -1, offset: 0, height: 12, width: 200, message: "", now: Date.parse("2026-12-02T00:00:00Z") };

  test("Pull Requests reviews: the column and the badge, and the same width on every row", () => {
    const rows = [pr(2), pr(3)];
    const out = reviewsView.render(rows, { ...ui, decor: reviewsDecor }).map(strip);
    expect(out.find((l) => l.includes("PR 2"))).toMatch(/c1\s+PR 2 ⟳ re-review/);
    expect(out[1]).toMatch(/\bmine\s+title/);
    expect(new Set(out.map((l) => textWidth(l))).size).toBe(1);
  });

  test("Pull Requests mine: the column and the badge; with no decorations, exactly today's", () => {
    const rows = [pr(2)];
    expect(prsView.render(rows, { ...ui, decor: reviewsDecor }).map(strip).join("\n")).toMatch(/c1\s+PR 2 ⟳ re-review/);
    expect(prsView.render(rows, { ...ui, decor: { rows: new Map(), columns: [] } })).toEqual(prsView.render(rows, ui));
    expect(reviewsView.render(rows, { ...ui, decor: { rows: new Map(), columns: [] } })).toEqual(reviewsView.render(rows, ui));
  });
});

describe("a selected or quiet row with badges", () => {
  // a badge painted in its own colour starts with its colour code; drawn with its row, it does not
  const PURPLE = "\x1b[35m";
  const badge = { badges: [{ text: "◆ mark", color: "purple" as const }], fields: { f: "v" } };
  const ui = { selected: -1, offset: 0, height: 12, width: 200, message: "", now: Date.parse("2026-12-02T00:00:00Z") };
  const lineOf = (out: string[], text: string) => out.find((l) => strip(l).includes(text))!;
  const sameWidth = (out: string[]) => new Set(out.map((l) => textWidth(strip(l)))).size === 1;

  test("Tickets: the badge is painted on a plain row, and drawn with the row when it is selected or silenced", () => {
    const list = rank([work("ENG-1"), work("ENG-2"), work("ENG-3")]);
    const decor: ListDecor = { rows: new Map(["ENG-1", "ENG-2", "ENG-3"].map((k) => [k, badge])), columns: ["f"] };
    const out = renderWorklist(list, { selected: 0, offset: 0, height: 12, width: 120, message: "", notes: [], filter: "", now: 0, silenced: new Set(["uENG-3"]), bound: "", decor });
    const selected = lineOf(out, "title ENG-1");
    const plain = lineOf(out, "title ENG-2");
    const silenced = lineOf(out, "title ENG-3");
    expect(plain).toContain(`${PURPLE}◆ mark`);
    expect(selected).toContain("\x1b[7m");
    expect(silenced).toContain("\x1b[2m");

    for (const row of [selected, silenced]) {
      expect(strip(row)).toContain("◆ mark");
      expect(row).not.toContain(`${PURPLE}◆ mark`);
    }

    expect(sameWidth(out)).toBe(true);
  });

  test("Pull Requests, both tables: the same for a selected row and a draft", () => {
    const rows = [pr(1), pr(2), pr(3, { draft: true })];
    const decor: ListDecor = { rows: new Map(rows.map((r) => [r.url, badge])), columns: ["f"] };

    for (const view of [prsView, reviewsView]) {
      const out = view.render(rows, { ...ui, selected: 0, decor });
      const selected = lineOf(out, "PR 1");
      const plain = lineOf(out, "PR 2");
      const draft = lineOf(out, "PR 3");
      expect(plain).toContain(`${PURPLE}◆ mark`);

      for (const row of [selected, draft]) {
        expect(strip(row)).toContain("◆ mark");
        expect(row).not.toContain(`${PURPLE}◆ mark`);
      }

      expect(sameWidth(out)).toBe(true);
    }
  });
});

describe("listDecorateReader", () => {
  test("with no decorator naming the list, nothing is gathered and nothing runs", () => {
    let gathered = 0;
    let ran = 0;

    const read = listDecorateReader(
      "tickets",
      () => [spec("cards"), spec("prs-only", ["prs"])],
      () => {
        ran++;

        return new Map();
      },
    );

    expect(
      read(() => {
        gathered++;

        return { input: {}, key: "k" };
      }),
    ).toBeUndefined();

    expect([gathered, ran]).toEqual([0, 0]);
  });

  test("with one, its records become the list's decor, and a failed one says so", () => {
    const read = listDecorateReader("prs", () => [spec("re", ["prs"])], (list, specs, _input, key) => {
      expect([list, specs.map((s) => s.id), key]).toEqual(["prs", ["re"], "k"]);

      return new Map([["re", record({ u: { badges: [{ text: "⟳" }] } }, "timed out after 10s")]]);
    });

    const got = read(() => ({ input: {}, key: "k" }));
    expect(got?.decor.rows.get("u")).toEqual({ badges: [{ text: "⟳" }], fields: {} });
    expect(got?.error).toBe("decorator re: timed out after 10s");
    expect(decorSignature(got)).not.toBe(decorSignature(undefined));
  });
});
