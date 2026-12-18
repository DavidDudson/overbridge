import { describe, expect, test } from "bun:test";
import type { GhReply, GhRequest } from "../src/gh-bulk-api";
import { COMMENTS_KEPT, type GhItem, ItemKind, mapItem } from "../src/gh-bulk";
import { BODY_MAX_CHARS, type BriefDeps, buildBrief } from "../src/item-brief";
import type { UniqueMode } from "../src/branch-unique";
import { fakeProvider } from "./helpers/fake-provider";

const issue = (o: Partial<GhItem> = {}): GhItem => ({ number: 12, kind: ItemKind.Issue, repo: "o/r", title: "Add dark mode", state: "OPEN", url: "https://gh/12", labels: ["ui"], body: "the body", complete: true, ...o });
const pr = (n: number, head: string): GhItem => ({ number: n, kind: ItemKind.Pr, repo: "o/r", title: "pr " + n, state: "OPEN", url: "https://gh/" + n, labels: [], head, checks: "SUCCESS", isDraft: false, complete: true });

const harness = (over: Partial<BriefDeps> = {}, reply: (r: GhRequest) => GhReply = () => ({})) => {
  const asked: GhRequest[] = [];

  const deps: BriefDeps = {
    provider: fakeProvider([{ id: "12", title: "Add dark mode", url: "u" }], "github", [], {}),
    slug: "o/r",
    ask: async (req) => {
      asked.push(req);

      return reply(req);
    },
    branches: () => [],
    claims: () => [],
    self: "ws1",
    fresh: false,
    ...over,
  };

  return { deps, asked };
};

const itemReply = (i: GhItem | null) => (r: GhRequest): GhReply => (r.op === "items" && r.need === "meta" ? { items: { 12: { item: i, ageMs: 0, source: "live" } } } : r.op === "heads" ? { list: [], byHead: {}, ageMs: 0 } : {});

describe("item brief branch name", () => {
  const stale = (over: Partial<BriefDeps> = {}, heads: GhItem[] = []) =>
    harness({ branches: () => ["main", "origin/feat/12-add-dark-mode"], ahead: () => 40, now: () => 1_800_000_000_000, ...over }, (r) => (r.op === "heads" ? { list: heads, byHead: {}, ageMs: 0 } : itemReply(issue())(r)));

  test("a stale remote branch (merged under another PR) gets a stamped proposal", async () => {
    const { deps } = stale({}, [{ ...pr(9, "feat/12-add-dark-mode"), state: "MERGED" }]);
    const b = await buildBrief("12", deps);
    expect(b.ok && b.proposedBranch).toBe("feat/12-add-dark-mode-0hv05c");
  });

  test.each<[string, Partial<BriefDeps>, GhItem[]]>([
    ["an open PR", {}, [pr(9, "feat/12-add-dark-mode")]],
    ["a claim", { claims: () => [{ ws: "w", repo: "r", branch: "feat/12-add-dark-mode" }] }, []],
    ["commits ahead with no merged PR", {}, []],
  ])("a live branch with %s keeps its name", async (_name, over, heads) => {
    const { deps } = stale(over, heads);
    const b = await buildBrief("12", deps);
    expect(b.ok && b.proposedBranch).toBe("feat/12-add-dark-mode");
  });

  test.each<[UniqueMode, string]>([
    ["always", "feat/12-add-dark-mode-0hv05c"],
    ["never", "feat/12-add-dark-mode"],
  ])("unique: %s", async (unique, want) => {
    const { deps } = stale({ unique, branches: () => ["main"] });
    const b = await buildBrief("12", deps);
    expect(b.ok && b.proposedBranch).toBe(want);
  });

  test("a claimed stamped branch is proposed again, not a new stamp", async () => {
    const claims = () => [{ ws: "w", repo: "r", branch: "feat/12-add-dark-mode-0hv05c" }];
    const { deps } = stale({ claims, branches: () => ["main", "origin/feat/12-add-dark-mode", "feat/12-add-dark-mode-0hv05c"] });
    const b = await buildBrief("12", deps);
    expect(b.ok && b.proposedBranch).toBe("feat/12-add-dark-mode-0hv05c");
  });

  test("a free name is not stamped", async () => {
    const { deps } = stale({ branches: () => ["main"] });
    const b = await buildBrief("12", deps);
    expect(b.ok && b.proposedBranch).toBe("feat/12-add-dark-mode");
  });
});

describe("item brief", () => {
  test("reads item, branch, prs and claim into one document", async () => {
    const { deps } = harness(
      { branches: () => ["main", "origin/feat/12-old-try", "feat/12-add-dark-mode"], claims: () => [{ ws: "ws1", repo: "r", branch: "feat/12-add-dark-mode" }] },
      itemReply(issue({ comments: [{ author: "a", body: "hi" }], commentCount: 14 })),
    );

    const b = await buildBrief("12", deps);

    if (!b.ok) throw new Error("expected ok");
    expect(b).toMatchObject({ id: "12", title: "Add dark mode", labels: ["ui"], body: "the body", proposedBranch: "feat/12-add-dark-mode", mine: true });
    expect(b.comments).toEqual({ total: 14, shown: [{ author: "a", body: "hi" }] });
    expect(b.lineage.map((n) => n.id)).toEqual(["12"]);
    expect(b.branches.sort()).toEqual(["feat/12-add-dark-mode", "feat/12-old-try"]);
    expect(b.claimedBy).toEqual([{ ws: "ws1", repo: "r", branch: "feat/12-add-dark-mode" }]);
  });

  test("a claim by another workspace is reported, not mine", async () => {
    const { deps } = harness({ claims: () => [{ ws: "other", repo: "r", branch: "feat/12-add-dark-mode" }] }, itemReply(issue()));
    const b = await buildBrief("12", deps);
    expect(b.ok && b.mine).toBe(false);
    expect(b.ok && b.claimedBy.map((c) => c.ws)).toEqual(["other"]);
  });

  test("open PRs come from the proposed branch and from PRs closing the issue", async () => {
    const { deps, asked } = harness({}, (r): GhReply => {
      if (r.op === "items" && r.need === "meta") return { items: { 12: { item: issue({ closedBy: [{ number: 31, state: "OPEN" }, { number: 32, state: "MERGED" }] }), ageMs: 0, source: "live" } } };

      if (r.op === "heads") return { list: [pr(30, "feat/12-add-dark-mode")], ageMs: 0 };

      return { items: { 31: { item: pr(31, "other"), ageMs: 0, source: "live" } } };
    });

    const b = await buildBrief("12", deps);
    expect(b.ok && b.prs.map((p) => p.number)).toEqual([30, 31]);
    expect(asked.some((r) => r.op === "items" && r.numbers.join() === "31")).toBe(true);
    // the head of a listed PR is not repeated as a bare branch
    expect(b.ok && b.prs[0]).toMatchObject({ head: "feat/12-add-dark-mode", checks: "SUCCESS", draft: false });
  });

  test("a long body is cut and flagged", async () => {
    const { deps } = harness({}, itemReply(issue({ body: "x".repeat(BODY_MAX_CHARS + 5) })));
    const b = await buildBrief("12", deps);
    expect(b.ok && b.body?.length).toBe(BODY_MAX_CHARS);
    expect(b.ok && b.bodyTruncated).toBe(true);
  });

  test("an unknown item fails at the item step with the command to run", async () => {
    const { deps } = harness({}, itemReply(null));
    expect(await buildBrief("12", deps)).toEqual({ ok: false, step: "item", error: "12: not found", done: [], next: "overbridge item view 12" });
  });

  test("a failing PR read names the step, what finished and the next command", async () => {
    const { deps } = harness({}, (r) => {
      if (r.op === "heads") throw new Error("rate limited");

      return itemReply(issue())(r);
    });

    expect(await buildBrief("12", deps)).toEqual({ ok: false, step: "prs", error: "rate limited", done: ["item", "branch"], next: "overbridge gh prs --head feat/12-add-dark-mode --json" });
  });

  test("a failing claim read points at status", async () => {
    const throwing = (): never => {
      throw new Error("state unreadable");
    };

    const { deps } = harness({ claims: throwing }, itemReply(issue()));
    const b = await buildBrief("12", deps);
    expect(b).toMatchObject({ ok: false, step: "claim", done: ["item", "branch", "prs"], next: "overbridge status --all" });
  });

});

describe("item brief variants and failed reads", () => {
  test("a Jira item reads its title from the provider and finds PRs by search", async () => {
    const provider = fakeProvider([{ id: "ENG-7", title: "Fix it", url: "u" }], "jira");
    const { deps, asked } = harness({ provider }, (r) => (r.op === "search" ? { list: [pr(40, "feat/ENG-7-fix-it")], total: 1 } : { list: [] }));
    const b = await buildBrief("ENG-7", deps);
    expect(b).toMatchObject({ ok: true, title: "Fix it", prs: [{ number: 40 }], proposedBranch: "feat/ENG-7-fix-it" });
    expect(b.ok && b.body).toBeUndefined();
    expect(asked.find((r) => r.op === "search")).toMatchObject({ query: "repo:o/r is:pr is:open ENG-7" });
  });

  test("a #-prefixed id is read as the bare id everywhere", async () => {
    const { deps } = harness({ claims: () => [{ ws: "ws1", repo: "r", branch: "feat/12-add-dark-mode" }] }, itemReply(issue()));
    const b = await buildBrief("#12", deps);
    expect(b).toMatchObject({ ok: true, id: "12", mine: true });
  });

  test("a failed read of the closing PRs or of the id search fails the prs step", async () => {
    const closing = harness({}, (r): GhReply => (r.op === "items" && r.need === "state" ? { items: {}, error: "rate limited" } : itemReply(issue({ closedBy: [{ number: 31, state: "OPEN" }] }))(r)));
    expect(await buildBrief("12", closing.deps)).toMatchObject({ ok: false, step: "prs", error: "rate limited" });

    const search = harness({}, (r): GhReply => (r.op === "search" ? { error: "gh failed" } : itemReply(issue())(r)));
    expect(await buildBrief("12", search.deps)).toMatchObject({ ok: false, step: "prs", error: "gh failed" });
  });

  test("a PR's head is claimed but not repeated among the bare branches", async () => {
    const { deps } = harness(
      { branches: () => ["origin/feat/12-alt", "feat/12-old-try"], claims: () => [{ ws: "other", repo: "r", branch: "feat/12-alt" }] },
      (r): GhReply => (r.op === "heads" ? { list: [pr(30, "feat/12-alt")], ageMs: 0 } : itemReply(issue())(r)),
    );

    const b = await buildBrief("12", deps);
    expect(b.ok && b.branches).toEqual(["feat/12-old-try"]);
    expect(b.ok && b.claimedBy.map((c) => c.ws)).toEqual(["other"]);
  });

  test("the title in a failed branch step's next command is shell-quoted", async () => {
    const provider = { ...fakeProvider([{ id: "12", title: "x", url: "u" }]), branchName: (): string => { throw new Error("no template") } };
    const { deps } = harness({ provider }, itemReply(issue({ title: "it's $(rm -rf /)" })));
    const b = await buildBrief("12", deps);
    expect(b).toMatchObject({ ok: false, step: "branch", next: "overbridge item branch 12 --title 'it'\\''s $(rm -rf /)'" });
  });

  test("fresh is passed to every read", async () => {
    const { deps, asked } = harness({ fresh: true }, itemReply(issue()));
    await buildBrief("12", deps);
    expect(asked.length).toBeGreaterThan(0);
    expect(asked.every((r) => r.fresh === true)).toBe(true);
  });
});

describe("issue comments in the bulk read", () => {
  test("mapItem keeps the newest comments and the total", () => {
    const node = { __typename: "Issue", number: 5, title: "t", state: "OPEN", url: "u", labels: { nodes: [] }, comments: { totalCount: 30, nodes: [{ createdAt: "2026-01-01T00:00:00Z", body: "x".repeat(5000), author: { login: "me" } }] } };
    const item = mapItem(node, "o/r")!;
    expect(item.commentCount).toBe(30);
    expect(item.comments).toHaveLength(1);
    expect(item.comments![0]).toMatchObject({ author: "me", at: "2026-01-01T00:00:00Z" });
    expect(item.comments![0]!.body.length).toBe(2000);
    expect(COMMENTS_KEPT).toBe(10);
  });
});
