/**
 * Records the TypeScript `overbridge gh` behaviour as golden fixtures for the Rust port (`crates/ob-gh`): GraphQL reply
 * parsing, and whole `overbridge gh` runs (arguments in; every query sent, its reply, stdout, stderr, exit code out).
 * Run: `bun tools/record-gh-bulk-fixtures.ts`. The Rust tests read `crates/ob-gh/tests/fixtures/gh-bulk.json`.
 */
import { GhBulk, type GhRun, parseHeads, parseItems, parseSearch } from "../src/gh-bulk";
import { ghCommand } from "../src/gh-bulk-cmd";
import type { JsonObject } from "../src/json";

const REPO = "acme/app";
const SHA = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
const NOW = 1_000_000;

const author = (login: string) => ({ login });
const labels = (...names: string[]) => ({ nodes: names.map((name) => ({ name })) });
const repo = (slug: string) => ({ nameWithOwner: slug });

const issue = (n: number, o: JsonObject = {}): JsonObject => ({
  __typename: "Issue",
  number: n,
  title: "issue " + n,
  state: "OPEN",
  url: "https://github.com/" + REPO + "/issues/" + n,
  closedAt: null,
  updatedAt: "2026-03-01T10:00:00Z",
  body: "Body of issue " + n,
  author: author("alice"),
  repository: repo(REPO),
  labels: labels("bug", "p1"),
  closedByPullRequestsReferences: { nodes: [{ number: 10, state: "OPEN" }] },
  comments: { totalCount: 2, nodes: [{ createdAt: "2026-03-01T11:00:00Z", body: "first", author: author("bob") }, { createdAt: "2026-03-02T11:00:00Z", body: "second \u{1F600}", author: null }] },
  ...o,
});

const pr = (n: number, o: JsonObject = {}): JsonObject => ({
  __typename: "PullRequest",
  number: n,
  title: "pr " + n,
  state: "OPEN",
  url: "https://github.com/" + REPO + "/pull/" + n,
  closedAt: null,
  mergedAt: null,
  updatedAt: "2026-03-03T10:00:00Z",
  body: "Body of pr " + n,
  isDraft: false,
  headRefName: "b" + n,
  baseRefName: "main",
  headRefOid: SHA,
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  reviewDecision: "APPROVED",
  author: author("carol"),
  repository: repo(REPO),
  labels: labels(),
  closingIssuesReferences: { nodes: [{ number: 1 }] },
  reviewThreads: { nodes: [{ isResolved: true }, { isResolved: false }, { isResolved: false }] },
  commits: { nodes: [{ commit: { statusCheckRollup: { state: "SUCCESS" } } }] },
  ...o,
});

const WORLD = new Map<number, JsonObject>(Object.entries({
  1: issue(1),
  2: issue(2, { state: "CLOSED", closedAt: "2026-02-02T03:04:05Z", closedByPullRequestsReferences: { nodes: [{ number: 11, state: "MERGED" }] }, comments: { totalCount: 0, nodes: [] } }),
  10: pr(10),
  11: pr(11, { isDraft: true, mergeable: "UNKNOWN", reviewDecision: null, commits: { nodes: [{ commit: { statusCheckRollup: { state: "PENDING" } } }] }, labels: labels("wip") }),
  12: pr(12, { state: "MERGED", mergedAt: "2026-02-10T00:00:00Z", closedAt: "2026-02-10T00:00:00Z", commits: { nodes: [] }, headRefOid: "f".repeat(40) }),
  20: issue(20, { body: "x".repeat(20_050) + "tail", repository: repo("other/repo") }),
}).map(([k, v]) => [Number(k), v]));

const W = (n: number): JsonObject => WORLD.get(n) ?? {};

const BRANCHES = new Map<string, number[]>([["b10", [10]], ["b11", [11, 12]], ["gone", []]]);
const COST = { cost: 1, remaining: 4321, resetAt: "2099-01-01T00:00:00Z" };

interface Call {
  query: string;
  variables: Record<string, string>;
  reply: string;
}

const flags = (args: string[]) => {
  const out: Record<string, string> = {};

  for (let i = 0; i < args.length - 1; i++) {
    if (args[i] !== "-f") continue;
    const pair = args[i + 1]!;
    const at = pair.indexOf("=");
    out[pair.slice(0, at)] = pair.slice(at + 1);
  }

  return out;
};

/** A GitHub that holds WORLD and BRANCHES; every call is logged with its reply. */
function fakeGithub(calls: Call[]): GhRun {
  return async (args) => {
    const vars = flags(args);
    const query = vars.query ?? "";
    let reply: JsonObject;

    if (query.includes("issueOrPullRequest")) {
      const node: JsonObject = {};
      const errors: JsonObject[] = [];

      for (const m of query.matchAll(/i(\d+):issueOrPullRequest/g)) {
        const found = WORLD.get(Number(m[1]));
        // SAFETY: every WORLD node carries a repository object, built by issue() and pr() above.
        const mine = found && (found.repository as JsonObject).nameWithOwner === (vars.owner + "/" + vars.name);
        node["i" + m[1]] = mine ? found : null;

        if (!mine) errors.push({ type: "NOT_FOUND", path: ["repository", "i" + m[1]], message: "Could not resolve to an issue or pull request" });
      }

      reply = { data: { rateLimit: COST, repository: node } };

      if (errors.length) reply.errors = errors;
    } else if (query.includes("headRefName:")) {
      const node: JsonObject = {};

      [...query.matchAll(/h(\d+):pullRequests\(headRefName:"([^"]+)"/g)].forEach((m) => {
        node["h" + m[1]] = { nodes: (BRANCHES.get(m[2]!) ?? []).map((n) => W(n)) };
      });

      reply = { data: { rateLimit: COST, repository: node } };
    } else {
      const q = vars.q ?? "";
      const nodes = [...WORLD.values()].filter((w) => (q.includes("is:pr") ? w.__typename === "PullRequest" : q.includes("is:issue") ? w.__typename === "Issue" : true));
      reply = { data: { rateLimit: COST, search: { issueCount: nodes.length + 3, nodes } } };
    }

    const stdout = JSON.stringify(reply);
    calls.push({ query, variables: Object.fromEntries(Object.entries(vars).filter(([k]) => k !== "query")), reply: stdout });

    return { stdout, stderr: "", code: 0 };
  };
}

interface CmdCase {
  name: string;
  args: string[];
  repo: string | null;
  claimed?: { repo: string; pr: number; head?: string };
}

const CMDS: CmdCase[] = [
  { name: "issues mixed with a missing one", args: ["issues", "1", "2", "99"], repo: REPO },
  { name: "issues json fields", args: ["issues", "1", "10", "--json", "--fields", "number,title,labels,state"], repo: REPO },
  { name: "issues body", args: ["issues", "1", "--body", "--fields", "number,body"], repo: REPO },
  { name: "issues long body json", args: ["issues", "other/repo#20", "--json", "--fields", "number,body"], repo: REPO },
  { name: "issues two repos", args: ["issues", "1", "other/repo#20", "10"], repo: REPO },
  { name: "issues two repos json", args: ["issues", "1", "other/repo#20", "--json"], repo: REPO },
  { name: "ref without a repo and no default", args: ["issues", "#1", "acme/app#10"], repo: null },
  { name: "pr-state three", args: ["pr-state", "10", "11", "12"], repo: REPO },
  { name: "pr-state json", args: ["pr-state", "10", "11", "--json"], repo: REPO },
  { name: "pr-state claimed with head", args: ["pr-state"], repo: REPO, claimed: { repo: REPO, pr: 10, head: SHA } },
  { name: "pr-state claimed no head", args: ["pr-state"], repo: REPO, claimed: { repo: REPO, pr: 11 } },
  { name: "linked", args: ["linked", "1", "10", "12", "99"], repo: REPO },
  { name: "linked json", args: ["linked", "1", "10", "--json"], repo: REPO },
  { name: "prs by head", args: ["prs", "--head", "b10", "--head", "b11", "--head", "gone", "--state", "all"], repo: REPO },
  { name: "prs by head json", args: ["prs", "--head", "b11", "--json"], repo: REPO },
  { name: "prs search", args: ["prs", "--search", "fix login", "--limit", "5"], repo: REPO },
  { name: "search issues", args: ["search", "login", "bug", "--type", "issues", "--repo", REPO], repo: REPO },
  { name: "search json", args: ["search", "x", "--json", "--fields", "number,kind,repo"], repo: null },
  { name: "search all states", args: ["search", "x", "--state", "all", "--type", "prs"], repo: REPO },
  { name: "usage on no subcommand", args: [], repo: REPO },
  { name: "usage on issues without numbers", args: ["issues"], repo: REPO },
  { name: "bad ref", args: ["issues", "abc"], repo: REPO },
  { name: "no repo", args: ["issues", "5"], repo: null },
  { name: "unknown field", args: ["issues", "1", "--fields", "nope"], repo: REPO },
  { name: "bad limit", args: ["search", "x", "--limit", "0"], repo: REPO },
  { name: "bad type", args: ["search", "x", "--type", "wikis"], repo: REPO },
  { name: "bad repo flag", args: ["issues", "1", "--repo", "nope"], repo: REPO },
  { name: "pr-state nothing claimed", args: ["pr-state"], repo: REPO },
];

async function recordCmd(c: CmdCase) {
  const calls: Call[] = [];
  const out: string[] = [];
  const err: string[] = [];
  const local = new GhBulk({ run: fakeGithub(calls), now: () => NOW, sleep: async () => undefined, windowMs: 0 });

  const deps = {
    send: async () => undefined,
    repo: () => c.repo ?? undefined,
    claimed: () => c.claimed,
    out: (t: string) => void out.push(t),
    err: (t: string) => void err.push(t),
    local,
  };

  try {
    const exit = await ghCommand(c.args, deps);

    return { ...c, calls, out, err, exit };
  } catch (e) {
    return { ...c, calls, out, err, throws: e instanceof Error ? e.message : String(e) };
  }
}

const reply = (data: JsonObject, errors?: JsonObject[]) => {
  const body: JsonObject = { data };

  if (errors) body.errors = errors;

  return JSON.stringify(body);
};

const attempt = <T>(f: () => T) => {
  try {
    return { ok: f() };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
};

const parseCases = () => {
  const items = (name: string, numbers: number[], text: string, slug = REPO) => ({ fn: "items", name, repo: slug, numbers, reply: text, expected: attempt(() => parseItems(text, slug, numbers)) });
  const heads = (name: string, hs: string[], text: string) => ({ fn: "heads", name, repo: REPO, heads: hs, reply: text, expected: attempt(() => parseHeads(text, REPO, hs)) });
  const search = (name: string, text: string, fallback = "") => ({ fn: "search", name, repo: fallback, reply: text, expected: attempt(() => parseSearch(text, fallback)) });
  const notFound = (n: number) => ({ type: "NOT_FOUND", path: ["repository", "i" + n], message: "missing" });

  return [
    items("issue, open pr, merged pr", [1, 10, 12], reply({ rateLimit: COST, repository: { i1: W(1), i10: W(10), i12: W(12) } })),
    items("pending draft pr", [11], reply({ rateLimit: COST, repository: { i11: W(11) } })),
    items("not found becomes null", [1, 99], reply({ rateLimit: COST, repository: { i1: W(1), i99: null } }, [notFound(99)])),
    items("transient error on an alias fails", [1, 2], reply({ repository: { i1: W(1), i2: null } }, [{ type: "INTERNAL", path: ["repository", "i2"], message: "boom" }])),
    items("error without a path fails", [1], reply({ repository: { i1: W(1) } }, [{ type: "SERVICE_UNAVAILABLE", message: "down" }])),
    items("error on another alias is ignored", [1], reply({ repository: { i1: W(1) } }, [{ type: "INTERNAL", path: ["rateLimit"], message: "x" }])),
    items("repository null", [1], reply({ repository: null }, [notFound(1)])),
    items("no data", [1], JSON.stringify({ errors: [{ message: "Bad credentials" }] })),
    items("no data, no errors", [1], "{}"),
    items("not json", [1], "<html>"),
    items("node naming another repo", [20], reply({ repository: { i20: W(20) } })),
    items("fallback repo when node has none", [1], reply({ repository: { i1: { ...W(1), repository: undefined } } })),
    items("empty strings and unusual values", [1, 10], reply({ repository: { i1: { number: 1, title: null, state: 5, labels: { nodes: [{ name: 7 }, { name: "ok" }] } }, i10: pr(10, { commits: { nodes: [{ commit: { statusCheckRollup: { state: "" } } }] }, isDraft: "yes", reviewThreads: null }) } })),
    heads("two branches", ["b10", "b11"], reply({ rateLimit: COST, repository: { h0: { nodes: [W(10)] }, h1: { nodes: [W(11), W(12)] } } })),
    heads("empty branch", ["gone"], reply({ repository: { h0: { nodes: [] } } })),
    heads("branch error", ["b10"], reply({ repository: { h0: null } }, [{ type: "INTERNAL", path: ["repository", "h0"], message: "oops" }])),
    search("mixed", reply({ rateLimit: COST, search: { issueCount: 5, nodes: [W(1), W(10), { nope: true }] } }), "fb/repo"),
    search("empty", reply({ search: { issueCount: 0, nodes: [] } })),
    search("no search field", reply({})),
  ];
};

const cmds = [];

for (const c of CMDS) cmds.push(await recordCmd(c));


const path = import.meta.dir + "/../crates/ob-gh/tests/fixtures/gh-bulk.json";

await Bun.write(path, JSON.stringify({ parse: parseCases(), cmds }, null, 1) + "\n");

console.log("wrote", path, cmds.length, "commands");
