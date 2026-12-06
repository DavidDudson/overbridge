import { describe, expect, test } from "bun:test";
import { ghCommand, type GhDeps, groupRefs, parseRef, renderItems } from "../src/gh-bulk-cmd";
import { GhBulk, type GhItem, ItemKind, Need } from "../src/gh-bulk";
import type { GhReply, GhRequest } from "../src/gh-bulk-api";

const item = (n: number, o: Partial<GhItem> = {}): GhItem => ({ number: n, kind: ItemKind.Issue, repo: "o/r", title: "t" + n, state: "OPEN", url: "u" + n, labels: [], complete: true, ...o });

function harness(reply: (req: GhRequest) => GhReply | undefined, o: Partial<GhDeps> = {}) {
  const sent: GhRequest[] = [];
  const out: string[] = [];
  const err: string[] = [];

  const deps: GhDeps = {
    send: async (req) => {
      sent.push(req);

      return reply(req);
    },
    repo: () => "o/r",
    claimed: () => undefined,
    out: (t) => out.push(t),
    err: (t) => err.push(t),
    ...o,
  };

  return { deps, sent, out, err };
}

const itemsReply = (req: GhRequest): GhReply => {
  if (req.op !== "items") return {};

  return { items: Object.fromEntries(req.numbers.map((n) => [n, { item: n === 99 ? null : item(n, n % 2 ? { kind: ItemKind.Pr, checks: "SUCCESS" } : {}), ageMs: n === 3 ? 125_000 : 0, source: n === 3 ? ("cache" as const) : ("live" as const) }])) };
};

describe("refs", () => {
  test("numbers, #n and owner/name#n, grouped by repo in order", () => {
    expect(parseRef("12", "o/r")).toEqual({ repo: "o/r", number: 12 });
    expect(parseRef("#12", "o/r")).toEqual({ repo: "o/r", number: 12 });
    expect(parseRef("a/b#7", "o/r")).toEqual({ repo: "a/b", number: 7 });
    expect([...groupRefs(["1", "2", "a/b#3", "1"], "o/r")]).toEqual([["o/r", [1, 2]], ["a/b", [3]]]);
  });

  test("a bad token or no repo is an error", () => {
    expect(() => parseRef("x", "o/r")).toThrow("not an issue or PR number");
    expect(() => parseRef("5", undefined)).toThrow("no repo");
    expect(() => parseRef("0", "o/r")).toThrow("not an issue or PR number");
  });
});

describe("overbridge gh issues", () => {
  test("N numbers are one request, one line each with its age", async () => {
    const h = harness(itemsReply);
    const code = await ghCommand(["issues", "1", "2", "3", "99"], h.deps);

    expect(h.sent.length).toBe(1);
    expect(h.sent[0]).toMatchObject({ op: "items", repo: "o/r", numbers: [1, 2, 3, 99], need: Need.Meta });
    const lines = h.out.join("").trim().split("\n");

    expect(lines.length).toBe(4);
    expect(lines[0]).toContain("#1 pr OPEN");
    expect(lines[0]).toContain("(live)");
    expect(lines[2]).toContain("(cached 2m)");
    expect(lines[3]).toBe("#99 not found  (live)");
    expect(code).toBe(0);
  });

  test("two repos are one request each, sent together", async () => {
    const h = harness(itemsReply);
    await ghCommand(["issues", "1", "a/b#2", "--json"], h.deps);

    expect(h.sent.map((r) => (r.op === "items" ? r.repo : ""))).toEqual(["o/r", "a/b"]);
    expect(() => JSON.parse(h.out.join(""))).not.toThrow();
    expect(JSON.parse(h.out.join("")).length).toBe(2);
  });

  test("--json picks fields and adds age and source; no body unless asked", async () => {
    const h = harness(itemsReply);
    await ghCommand(["issues", "3", "--json", "--fields", "number,title"], h.deps);

    expect(JSON.parse(h.out.join(""))).toEqual([{ number: 3, title: "t3", source: "cache", ageSec: 125 }]);
    const body = harness(itemsReply);
    await ghCommand(["issues", "2", "--body"], body.deps);

    expect(body.sent[0]).toMatchObject({ body: true });
  });

  test("--fresh is passed on; an unknown field is refused", async () => {
    const h = harness(itemsReply);
    await ghCommand(["issues", "1", "--fresh"], h.deps);

    expect(h.sent[0]).toMatchObject({ fresh: true });
    await expect(ghCommand(["issues", "1", "--fields", "nope"], h.deps)).rejects.toThrow("unknown field");
  });

  test("a --repo that is not owner/name is refused with an example, before any request", async () => {
    const h = harness(itemsReply);

    await expect(ghCommand(["issues", "1", "--repo", "overbridge"], h.deps)).rejects.toThrow("--repo must be owner/name, got 'overbridge'; for example: overbridge gh issues 12 --repo acme/app");
    expect(h.sent.length).toBe(0);
  });

  test("no server: the same request runs against a local store in one call", async () => {
    const calls: string[][] = [];

    const local = new GhBulk({
      run: async (args) => {
        calls.push(args);

        return { stdout: JSON.stringify({ data: { repository: { i1: { __typename: "Issue", number: 1, title: "a", state: "OPEN", url: "u" }, i2: { __typename: "Issue", number: 2, title: "b", state: "CLOSED", url: "v" } } } }), stderr: "", code: 0 };
      },
      sleep: async () => undefined,
    });

    const h = harness(() => undefined, { local });
    await ghCommand(["issues", "1", "2"], h.deps);

    expect(calls.length).toBe(1);
    expect(h.out.join("")).toContain('#2 issue CLOSED');
  });

  test("a read error is reported on stderr and held data is still printed", async () => {
    const h = harness((req) => ({ ...itemsReply(req), error: "GitHub rate limit reached" }));
    await ghCommand(["issues", "1"], h.deps);

    expect(h.err.join("")).toContain("rate limit reached");
    expect(h.out.join("")).toContain("#1");
  });
});

describe("other subcommands", () => {
  test("pr-state reads live state; with no number it uses the claimed PR and its local head", async () => {
    const h = harness(itemsReply, { claimed: () => ({ repo: "o/r", pr: 5, head: "a".repeat(40) }) });
    await ghCommand(["pr-state"], h.deps);

    expect(h.sent[0]).toMatchObject({ op: "items", numbers: [5], need: Need.State, heads: { 5: "a".repeat(40) } });
    expect(h.out.join("")).toContain("checks:SUCCESS");
    await expect(ghCommand(["pr-state"], harness(itemsReply).deps)).rejects.toThrow("no PR number");
  });

  test("pr-state of several numbers is one request", async () => {
    const h = harness(itemsReply);
    await ghCommand(["pr-state", "1", "3", "5"], h.deps);

    expect(h.sent.length).toBe(1);
    expect(h.sent[0]).toMatchObject({ need: Need.State, numbers: [1, 3, 5] });
  });

  test("linked asks for links and prints what closes what", async () => {
    const h = harness((req) => (req.op === "items" ? { items: { 4: { item: item(4, { closedBy: [{ number: 9, state: "MERGED" }] }), ageMs: 0, source: "live" } } } : {}));
    await ghCommand(["linked", "4"], h.deps);

    expect(h.sent[0]).toMatchObject({ links: true });
    expect(h.out.join("")).toContain("#4 issue closed by #9 MERGED");
  });

  test("prs --head sends the branches together; --search adds repo, kind and state", async () => {
    const h = harness((req) => (req.op === "heads" ? { list: [item(3, { kind: ItemKind.Pr, head: "b" })], ageMs: 0 } : { list: [], total: 0, ageMs: 0 }));
    await ghCommand(["prs", "--head", "feat/a", "--head", "feat/b", "--state", "all"], h.deps);

    expect(h.sent[0]).toMatchObject({ op: "heads", repo: "o/r", heads: ["feat/a", "feat/b"], state: "all" });
    await ghCommand(["prs", "--search", "2818 OR 2819"], h.deps);

    expect(h.sent[1]).toMatchObject({ op: "search", query: "repo:o/r is:pr is:open 2818 OR 2819" });
    expect(h.out.join("")).toContain("no matches");
  });

  test("search has no implicit repo and takes a type", async () => {
    const h = harness(() => ({ list: [], total: 0, ageMs: 0 }));
    await ghCommand(["search", "label:bug", "crash", "--type", "issues"], h.deps);

    expect(h.sent[0]).toMatchObject({ op: "search", query: "is:issue label:bug crash" });
  });

  test("usage on nothing or an unknown subcommand", async () => {
    const h = harness(itemsReply);
    await expect(ghCommand([], h.deps)).rejects.toThrow("usage:");
    await expect(ghCommand(["issues"], h.deps)).rejects.toThrow("usage:");
    await expect(ghCommand(["issues", "1", "--bogus"], h.deps)).rejects.toThrow("usage:");
  });
});

test("renderItems says a PR's state only for an open one unless asked", () => {
  const closed = item(1, { kind: ItemKind.Pr, state: "MERGED", checks: "SUCCESS" });

  expect(renderItems([1], { 1: { item: closed, ageMs: 0, source: "live" } }, { json: false, fields: [], state: false })[0]).not.toContain("checks:");
  expect(renderItems([1], { 1: { item: closed, ageMs: 0, source: "live" } }, { json: false, fields: [], state: true })[0]).toContain("checks:SUCCESS");
});
