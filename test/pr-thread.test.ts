import { describe, expect, test } from "bun:test";
import { mkdirSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { AuditAction, type AuditRecord } from "../src/history";
import { bodyFileRefusal, type Held, REPLY_MARKER, ThreadOp, readThread, threadAction, type ThreadDeps, threadRefusal, type ThreadFacts } from "../src/pr-thread";
import type { Gh } from "../src/review-post";

const held: Held[] = [{ slug: "o/app", prs: new Set([7]), branches: new Set(["feat/x", "feat/y"]) }];
const bot = { login: "copilot-pull-request-reviewer", type: "Bot", ours: false };

/** A reply this command posted as the signed-in user, and a question the same user typed. */
const me = { login: "me", type: "User", ours: true };
const myQuestion = { login: "me", type: "User", ours: false };

const facts = (o: Partial<ThreadFacts> = {}): ThreadFacts => ({ id: "PRRT_abc12345", isResolved: false, slug: "o/app", pr: 7, headRef: "feat/x", fork: false, viewer: "me", comments: [bot], truncated: false, ...o });

describe("threadRefusal", () => {
  test("a bot's thread on a claimed PR is allowed, for both operations", () => {
    expect(threadRefusal(facts(), held, ThreadOp.Reply)).toBeUndefined();
    expect(threadRefusal(facts(), held, ThreadOp.Resolve)).toBeUndefined();
  });

  test("the viewer's own replies in a bot thread do not block it", () => {
    expect(threadRefusal(facts({ comments: [bot, me, bot] }), held, ThreadOp.Resolve)).toBeUndefined();
  });

  test("the user's own question in a bot thread makes it theirs, only this command's marked replies are skipped", () => {
    expect(threadRefusal(facts({ comments: [bot, myQuestion] }), held, ThreadOp.Resolve)).toContain("me wrote in this thread");
    expect(threadRefusal(facts({ comments: [bot, { ...me, login: "someone-else" }] }), held, ThreadOp.Resolve)).toContain("someone-else");
  });

  test("a thread a person opened is refused", () => {
    expect(threadRefusal(facts({ comments: [{ login: "alice", type: "User", ours: false }] }), held, ThreadOp.Reply)).toContain("not a bot");
    expect(threadRefusal(facts({ comments: [me] }), held, ThreadOp.Reply)).toContain("not a bot");
  });

  test("a person writing in a bot thread makes it theirs", () => {
    expect(threadRefusal(facts({ comments: [bot, { login: "alice", type: "User", ours: false }] }), held, ThreadOp.Resolve)).toContain("alice");
    expect(threadRefusal(facts({ comments: [bot, { login: "", type: "", ours: false }] }), held, ThreadOp.Resolve)).toContain("a person");
  });

  test("a PR this workspace does not claim is refused, by repo or by number", () => {
    expect(threadRefusal(facts({ slug: "o/other" }), held, ThreadOp.Reply)).toContain("not a PR this workspace claims");
    expect(threadRefusal(facts({ pr: 9, headRef: "feat/z" }), held, ThreadOp.Reply)).toContain("not a PR this workspace claims");
  });

  test("a claimed branch matches another layer of a stack, but not a fork's PR from a branch of that name", () => {
    expect(threadRefusal(facts({ pr: 9, headRef: "feat/y" }), held, ThreadOp.Reply)).toBeUndefined();
    expect(threadRefusal(facts({ pr: 9, headRef: "feat/y", fork: true }), held, ThreadOp.Reply)).toContain("not a PR this workspace claims");
  });

  test("the repo slug is compared without case", () => {
    expect(threadRefusal(facts({ slug: "O/App" }), held, ThreadOp.Reply)).toBeUndefined();
  });

  test("a thread that was not fully read is refused", () => {
    expect(threadRefusal(facts({ truncated: true }), held, ThreadOp.Resolve)).toContain("whole thread");
    expect(threadRefusal(facts({ comments: [] }), held, ThreadOp.Resolve)).toContain("whole thread");
  });

  test("resolving a resolved thread says so; replying to it is fine", () => {
    expect(threadRefusal(facts({ isResolved: true }), held, ThreadOp.Resolve)).toBe("already resolved");
    expect(threadRefusal(facts({ isResolved: true }), held, ThreadOp.Reply)).toBeUndefined();
  });
});

const node = (o: { comments?: { login?: string; type?: string; body?: string }[]; slug?: string; pr?: number; head?: string; cross?: boolean | null; total?: number | null; typename?: string; viewer?: string } = {}) => {
  const comments = o.comments ?? [{ login: "copilot-pull-request-reviewer", type: "Bot" }];
  const base = { number: o.pr ?? 7, headRefName: o.head ?? "feat/x", repository: { nameWithOwner: o.slug ?? "o/app" } };
  const pullRequest = o.cross === null ? base : { ...base, isCrossRepository: o.cross ?? false };
  const list = { nodes: comments.map((c) => ({ body: c.body ?? "", author: o.comments && c.login === undefined && c.type === undefined ? null : { login: c.login ?? "copilot-pull-request-reviewer", __typename: c.type ?? "Bot" } })) };

  return JSON.stringify({ data: { viewer: { login: o.viewer ?? "me" }, node: { __typename: o.typename ?? "PullRequestReviewThread", id: "PRRT_abc12345", isResolved: false, pullRequest, comments: o.total === null ? list : { totalCount: o.total ?? comments.length, ...list } } } });
};

function setup(reply: string, opts: { review?: boolean; mutation?: { ok: boolean; stderr?: string } } = {}) {
  const calls: string[][] = [];
  const records: AuditRecord[] = [];

  const gh: Gh = (args) => {
    calls.push(args);

    if (args.some((a) => a.startsWith("query=query"))) return { ok: true, stdout: reply, stderr: "" };

    return { ok: opts.mutation?.ok ?? true, stdout: "{}", stderr: opts.mutation?.stderr ?? "" };
  };

  const deps: ThreadDeps = { gh, held: () => held, isReview: () => opts.review === true, record: (_ws, action, target, ok, detail) => {
      const record: AuditRecord = { kind: "audit", at: 0, action, target, ok };

      if (detail) record.detail = detail;
      records.push(record);
    },
  };

  return { calls, records, deps };
}

const mutations = (calls: string[][]) => calls.filter((c) => c.some((a) => a.startsWith("query=mutation")));

describe("readThread", () => {
  test("reads the facts", () => {
    const t = readThread(() => ({ ok: true, stdout: node(), stderr: "" }), "PRRT_abc12345");

    expect(t).toEqual({ thread: { id: "PRRT_abc12345", isResolved: false, slug: "o/app", pr: 7, headRef: "feat/x", fork: false, viewer: "me", comments: [{ login: "copilot-pull-request-reviewer", type: "Bot", ours: false }], truncated: false } });
  });

  test("an id that is not a review thread, or unreadable output, is a message", () => {
    expect(readThread(() => ({ ok: true, stdout: node({ typename: "Issue" }), stderr: "" }), "x")).toEqual({ error: "x is not a pull request review thread id" });
    expect(readThread(() => ({ ok: true, stdout: "not json", stderr: "" }), "x")).toEqual({ error: "could not read the thread: gh printed no JSON" });
    expect(readThread(() => ({ ok: false, stdout: "", stderr: "HTTP 401\nmore" }), "x")).toEqual({ error: "could not read the thread: HTTP 401" });
  });

  test("a missing fork flag counts as a fork and a missing total as truncated; a marked body is ours", () => {
    const t = readThread(() => ({ ok: true, stdout: node({ cross: null, total: null, comments: [{ type: "Bot", login: "b" }, { type: "User", login: "me", body: `ok\n\n${REPLY_MARKER}\n` }] }), stderr: "" }), "x");

    expect(t).toMatchObject({ thread: { fork: true, truncated: true, comments: [{ ours: false }, { ours: true }] } });
    expect(readThread(() => ({ ok: true, stdout: node({ total: 150 }), stderr: "" }), "x")).toMatchObject({ thread: { truncated: true } });
  });

  test("a deleted author has no login or type", () => {
    const t = readThread(() => ({ ok: true, stdout: node({ comments: [{}] }), stderr: "" }), "x");

    expect(t).toMatchObject({ thread: { comments: [{ login: "", type: "", ours: false }] } });
  });
});

describe("threadAction", () => {
  test("replies with the text as a plain -f field, and logs it without the text", () => {
    const s = setup(node());
    const secret = "Claude says: Resolved \\n @file.txt";

    expect(threadAction("ws1", ThreadOp.Reply, "PRRT_abc12345", secret, s.deps)).toBe("replied on o/app#7 PRRT_abc12345");
    const m = mutations(s.calls);

    expect(m).toHaveLength(1);
    expect(m[0]).toContain(`body=${secret}\n\n${REPLY_MARKER}`);
    expect(m[0]).not.toContain("-F");
    expect(s.records).toEqual([{ kind: "audit", at: 0, action: AuditAction.PrReply, target: "o/app#7 PRRT_abc12345", ok: true, detail: `${secret.length} characters` }]);
    expect(JSON.stringify(s.records)).not.toContain("Resolved");
  });

  test("tells the caller which PR a successful action changed, and not a refused one", () => {
    const touched: string[] = [];
    const s = setup(node());
    const deps: ThreadDeps = { ...s.deps, touched: (slug, pr) => void touched.push(slug + "#" + pr) };

    threadAction("ws1", ThreadOp.Resolve, "PRRT_abc12345", undefined, deps);
    expect(touched).toEqual(["o/app#7"]);

    const human = setup(node({ comments: [{ login: "alice", type: "User" }] }));
    expect(() => threadAction("ws1", ThreadOp.Resolve, "PRRT_abc12345", undefined, { ...human.deps, touched: (slug, pr) => void touched.push(slug + "#" + pr) })).toThrow();
    expect(touched).toEqual(["o/app#7"]);
  });

  test("resolves", () => {
    const s = setup(node());

    expect(threadAction("ws1", ThreadOp.Resolve, "PRRT_abc12345", undefined, s.deps)).toBe("resolved o/app#7 PRRT_abc12345");
    expect(mutations(s.calls)[0]!.join(" ")).toContain("resolveReviewThread");
  });

  test("a human thread sends nothing and is logged as refused", () => {
    const s = setup(node({ comments: [{ login: "alice", type: "User" }] }));

    expect(() => threadAction("ws1", ThreadOp.Resolve, "PRRT_abc12345", undefined, s.deps)).toThrow("not a bot");
    expect(mutations(s.calls)).toHaveLength(0);
    expect(s.records[0]).toMatchObject({ action: AuditAction.PrResolve, ok: false });
  });

  test("a review environment is refused before anything is read", () => {
    const s = setup(node(), { review: true });

    expect(() => threadAction("ws1", ThreadOp.Reply, "PRRT_abc12345", "hi", s.deps)).toThrow("review environment");
    expect(s.calls).toHaveLength(0);
    expect(s.records[0]).toMatchObject({ ok: false });
  });

  test("a bad id, an empty or oversized reply and a body on resolve are refused without a call", () => {
    const s = setup(node());

    expect(() => threadAction("ws1", ThreadOp.Reply, "x; rm -rf", "hi", s.deps)).toThrow("thread id");
    expect(() => threadAction("ws1", ThreadOp.Reply, "PRRT_abc12345", "  ", s.deps)).toThrow("needs text");
    expect(() => threadAction("ws1", ThreadOp.Reply, "PRRT_abc12345", "x".repeat(65_537), s.deps)).toThrow("longer than");
    expect(s.calls).toHaveLength(0);
  });

  test("an unclaimed PR is refused; so is a GitHub failure, with the first line of its message", () => {
    expect(() => threadAction("ws1", ThreadOp.Reply, "PRRT_abc12345", "hi", setup(node({ slug: "o/other" })).deps)).toThrow("not a PR this workspace claims");

    const s = setup(node(), { mutation: { ok: false, stderr: "HTTP 403: nope\nstack" } });

    expect(() => threadAction("ws1", ThreadOp.Resolve, "PRRT_abc12345", undefined, s.deps)).toThrow("GitHub refused: HTTP 403: nope");
    expect(s.records.at(-1)).toMatchObject({ ok: false });
  });
});

describe("bodyFileRefusal", () => {
  test("only a file inside the workspace or its scratch folder, never a symlink out of them", () => {
    const home = process.env.OVERBRIDGE_ROOT!;
    const ws = "bf1";
    mkdirSync(join(home, ws), { recursive: true });
    mkdirSync(join(home, ".overbridge", "tmp", ws), { recursive: true });
    mkdirSync(join(home, "other"), { recursive: true });
    writeFileSync(join(home, ws, "reply.md"), "hi");
    writeFileSync(join(home, ".overbridge", "tmp", ws, "reply.md"), "hi");
    writeFileSync(join(home, "other", "secret"), "s");
    symlinkSync(join(home, "other", "secret"), join(home, ws, "link"));

    expect(bodyFileRefusal(ws, join(home, ws, "reply.md"))).toBeUndefined();
    expect(bodyFileRefusal(ws, join(home, ".overbridge", "tmp", ws, "reply.md"))).toBeUndefined();
    expect(bodyFileRefusal(ws, join(home, "other", "secret"))).toContain("must be inside");
    expect(bodyFileRefusal(ws, join(home, ws, "link"))).toContain("must be inside");
    expect(bodyFileRefusal(ws, "/etc/passwd")).toContain("must be inside");
    expect(bodyFileRefusal(ws, join(home, ws, "missing"))).toContain("cannot be read");
    expect(bodyFileRefusal(ws, join(home, ws))).toContain("not a file");
  });
});
