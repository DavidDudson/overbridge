import { describe, expect, test } from "bun:test";
import type { CiState } from "../src/pr-look";
import { readPrs } from "../src/prlist-run";
import { textWidth } from "../src/term";
import { botIcon, decisionIcon, prsView } from "../src/prs-view";
import { activityOf, detailCommand, graphqlCommand, PARALLEL_CALLS, PRS_PER_CALL, readMyPrs, rowsFromDetails, searchFromGraphql, searchQuery } from "../src/prs-refresh";
import type { RunResult } from "../src/util";

describe("activityOf", () => {
  test("keeps each bot's newest review or comment; a person's account never counts, whatever its login", () => {
    const bot = (login: string) => ({ login, type: "Bot" });

    const view = {
      latestReviews: [{ author: bot("coderabbitai"), submittedAt: "2026-12-01T02:00:00Z" }],
      comments: [
        { author: bot("coderabbitai"), createdAt: "2026-12-01T01:00:00Z" },
        { author: bot("claude"), createdAt: "2026-12-01T03:00:00Z" },
        { author: { login: "coderabbitai-fan", type: "User" }, createdAt: "2026-12-01T04:00:00Z" },
        { author: { login: "claude" }, createdAt: "2026-12-01T05:00:00Z" },
      ],
    };

    expect(activityOf(view)).toEqual({ coderabbitai: "2026-12-01T02:00:00Z", claude: "2026-12-01T03:00:00Z" });
  });
});

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const node = (over: { number?: number; mergeable?: string; title?: string } = {}) => ({
  number: 7,
  url: "https://github.com/o/r/pull/7",
  title: "Fix",
  isDraft: false,
  updatedAt: "2026-11-11T00:00:00Z",
  state: "OPEN",
  mergeable: "MERGEABLE",
  reviewDecision: "APPROVED",
  author: { login: "a" },
  repository: { nameWithOwner: "o/r" },
  commits: { nodes: [{ commit: { statusCheckRollup: { state: "SUCCESS", contexts: { nodes: [{ __typename: "CheckRun", name: "ci", status: "COMPLETED", conclusion: "SUCCESS" }] } } } }] },
  latestReviews: { nodes: [{ author: { login: "copilot-pull-request-reviewer" }, state: "COMMENTED", url: "u" }] },
  ...over,
});

const reply = (...nodes: unknown[]) => JSON.stringify({ data: { nodes } });

const ok = (stdout: string): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

/** The search reply naming `count` PRs by id. */
const searchReply = (count: number, recent: unknown[] = []) =>
  JSON.stringify({ data: { search: { nodes: Array.from({ length: count }, (_, i) => ({ id: `PR_${i}` })) }, recent: { nodes: recent } } });

const idsOf = (cmd: string[]) => cmd.flatMap((a) => (a.startsWith("ids[]=") ? [a.slice(6)] : []));

/** A GitHub that answers the search with `count` ids and each detail call with a node per id, numbered from its id. */
const github = (count: number, detail: (cmd: string[]) => RunResult = (cmd) => ok(reply(...idsOf(cmd).map((id) => node({ number: Number(id.slice(3)) }))))) => {
  const calls: string[][] = [];

  const runner = (cmd: string[]): RunResult => {
    calls.push(cmd);

    return cmd.some((a) => a.includes("nodes(ids")) ? detail(cmd) : ok(searchReply(count));
  };

  return { runner, calls };
};

describe("my PRs read", () => {
  test("search scopes to author, state and orgs", () => {
    expect(searchQuery(["DavidDudson"])).toBe("is:pr is:open author:@me user:DavidDudson sort:updated-desc");
    expect(searchQuery([])).not.toContain("user:");
    expect(graphqlCommand([]).join(" ")).toContain("q=is:pr is:open author:@me");
  });
  test("a row carries the head's push time, and marks a check list cut at the page", () => {
    const pushedAt = "2026-11-10T00:00:00Z";
    const commit = (hasNextPage: boolean) => ({ committedDate: pushedAt, statusCheckRollup: { state: "FAILURE", contexts: { pageInfo: { hasNextPage }, nodes: [{ __typename: "CheckRun", name: "ci", status: "COMPLETED", conclusion: "FAILURE" }] } } });
    const [whole] = rowsFromDetails(reply({ ...node(), commits: { nodes: [{ commit: commit(false) }] } }));
    const [cut] = rowsFromDetails(reply({ ...node(), commits: { nodes: [{ commit: commit(true) }] } }));
    expect(whole).toMatchObject({ headPushedAt: pushedAt });
    expect(whole!.checksCut).toBeUndefined();
    expect(cut!.checksCut).toBe(true);
    expect(rowsFromDetails(reply(node()))[0]!.headPushedAt).toBeUndefined();
  });
  test("a pending rollup lists its running checks; an expected or settled one lists none", () => {
    const withRollup = (state: string) => ({ ...node(), commits: { nodes: [{ commit: { statusCheckRollup: { state, contexts: { nodes: [{ __typename: "StatusContext", context: "policy-bot: main", state: "PENDING" }, { __typename: "CheckRun", name: "ci", status: "COMPLETED", conclusion: "SUCCESS" }] } } } }] } });

    expect(rowsFromDetails(reply(withRollup("PENDING")))[0]!.pending).toEqual(["policy-bot: main"]);
    expect(rowsFromDetails(reply(withRollup("EXPECTED")))[0]!.pending).toBeUndefined();
    expect(rowsFromDetails(reply(node()))[0]!.pending).toBeUndefined();
  });
  test("a row carries merge state, checks, decision and bots", () => {
    const [row] = rowsFromDetails(reply(node()));
    expect(row).toMatchObject({ repo: "o/r", number: 7, mergeable: "MERGEABLE", ci: "success", decision: "APPROVED", draft: false });
    expect(row!.bots?.find((b) => b.name === "Copilot")?.state).toBe("reviewed");
  });
  test("a reply with no search or nodes is a failure; gh stderr wins when there is no data", async () => {
    expect(() => rowsFromDetails("{}")).toThrow("no pull requests");
    expect(() => searchFromGraphql("{}")).toThrow("no search results");
    await expect(readMyPrs([], () => ({ ok: false, code: 1, stdout: "", stderr: "boom\nmore" }))).rejects.toThrow("boom");
  });
  test("a node with errors but data still reads", async () => {
    const { runner } = github(1, () => ({ ok: false, code: 1, stdout: reply(node(), null), stderr: "partial" }));
    expect(await readMyPrs([], runner)).toHaveLength(1);
  });
  test("a detail call that fails twice fails the read, naming the step", async () => {
    const { runner } = github(9, (cmd) => (idsOf(cmd).includes("PR_8") ? { ok: false, code: 1, stdout: "", stderr: "HTTP 502" } : ok(reply(node()))));
    await expect(readMyPrs([], runner)).rejects.toThrow("gh api graphql failed: HTTP 502 (details)");
  });
  test("a detail call that fails once is tried again and the read succeeds", async () => {
    const failed = new Set<string>();

    const { runner, calls } = github(2, (cmd) => {
      const key = idsOf(cmd).join(",");

      if (!failed.has(key)) {
        failed.add(key);

        return { ok: false, code: 1, stdout: "", stderr: "HTTP 504" };
      }

      return ok(reply(...idsOf(cmd).map((id) => node({ number: Number(id.slice(3)) }))));
    });

    expect((await readMyPrs([], runner)).map((r) => r.number)).toEqual([0, 1]);
    expect(calls).toHaveLength(3);
  });
  test("a failed search names the step", async () => {
    await expect(readMyPrs([], () => ({ ok: false, code: 1, stdout: "", stderr: "HTTP 502" }))).rejects.toThrow("(search)");
  });
});

describe("my PRs view", () => {
  const rows = rowsFromDetails(reply(node(), node({ number: 8, mergeable: "CONFLICTING" })));
  const ui = { selected: 0, offset: 0, height: 12, width: 90, message: "", now: 0 };

  test("a conflict shows, pulses between two glyphs and animates the pane", () => {
    expect(prsView.animated(rows)).toBe(true);
    expect(prsView.animated([rows[0]!])).toBe(false);
    const a = prsView.render(rows, { ...ui, now: 0 }).map(strip).join("\n");
    const b = prsView.render(rows, { ...ui, now: 500 }).map(strip).join("\n");
    expect(a).toContain("󰉁");
    expect(b).toContain("󰈸");
    expect(a).toContain("1 conflicting");
  });
  test("glyphs", () => {
    expect(decisionIcon("APPROVED")).toBe("󰄬");
    expect(decisionIcon("")).toBe("·");
    expect(botIcon(undefined, "CodeRabbit")).toBe("·");
  });
  test("rows keep one width", () => {
    const widths = new Set(prsView.render(rows, ui).map((l) => textWidth(strip(l))));
    expect(widths.size).toBe(1);
  });
});

describe("my PRs read, edge cases", () => {
  test.each<[string, CiState]>([
    ["FAILURE", "failure"],
    ["ERROR", "failure"],
    ["PENDING", "pending"],
    ["SUCCESS", "success"],
  ])("GitHub rollup %s shows as %s", (state, expected) => {
    const withState = { ...node(), commits: { nodes: [{ commit: { statusCheckRollup: { state, contexts: { nodes: [] } } } }] } };
    expect(rowsFromDetails(reply(withState))[0]!.ci).toBe(expected);
  });
  test("readPrs routes prs through the GraphQL read", async () => {
    const { runner, calls } = github(1);
    const rows = await readPrs("prs", [], runner);

    expect(rows).toHaveLength(1);
    expect(calls.map((c) => c.slice(0, 3))).toEqual([["gh", "api", "graphql"], ["gh", "api", "graphql"]]);
  });
  test("one page of 100, and a failure with no output still names the exit code", async () => {
    expect(graphqlCommand([]).join(" ")).toContain("first:100");
    await expect(readMyPrs([], () => ({ ok: false, code: 4, stdout: "", stderr: "" }))).rejects.toThrow("exit 4");
  });
  test("control characters in API text never reach a row", () => {
    const [row] = rowsFromDetails(reply(node({ title: "evil\x1b]0;x\x07title" })));
    expect(row!.title).toBe("evil]0;xtitle");
  });
});

describe("sized reads", () => {
  test("the full read asks for the page it is given", () => {
    expect(graphqlCommand([], 7).join(" ")).toContain("first:7");
  });
  test("the search asks only for ids, so its cost does not grow with the details", () => {
    const search = graphqlCommand([]).join(" ");
    expect(search).not.toContain("mergeStateStatus");
    expect(search).not.toContain("reviewThreads");
    expect(detailCommand(["PR_a", "PR_b"])).toEqual(expect.arrayContaining(["ids[]=PR_a", "ids[]=PR_b"]));
  });
  test("details come in calls of PRS_PER_CALL, no more than PARALLEL_CALLS at once, rows in search order, merges last", async () => {
    const count = PRS_PER_CALL * PARALLEL_CALLS + 3;
    const merged = { number: 99, url: "https://github.com/o/r/pull/99", title: "Done", state: "MERGED", mergedAt: "2026-11-11T00:00:00Z", repository: { nameWithOwner: "o/r" } };
    const calls: string[][] = [];
    let inFlight = 0;
    let most = 0;

    const runner = async (cmd: string[]): Promise<RunResult> => {
      calls.push(cmd);

      if (!cmd.some((a) => a.includes("nodes(ids"))) {
        return ok(JSON.stringify({ data: { search: JSON.parse(searchReply(count)).data.search, recent: { nodes: [merged] } } }));
      }

      inFlight += 1;
      most = Math.max(most, inFlight);
      // let every call of the wave start before this one ends
      await Promise.resolve();
      inFlight -= 1;

      return ok(reply(...idsOf(cmd).map((id) => node({ number: Number(id.slice(3)) }))));
    };

    const rows = await readMyPrs([], runner);
    const details = calls.slice(1).map(idsOf);

    expect(details.map((d) => d.length)).toEqual([...Array<number>(PARALLEL_CALLS).fill(PRS_PER_CALL), 3]);
    expect(most).toBe(PARALLEL_CALLS);
    expect(rows.map((r) => r.number)).toEqual([...Array.from({ length: count }, (_, i) => i), 99]);
    expect(rows.at(-1)!.merged).toBe(true);
  });
});

describe("the list is one batch read the watch can trigger from", () => {
  test("each detail call asks for threads, mergeability, merge state, checks and branch of its PRs", () => {
    const cmd = detailCommand(["PR_a"]);
    expect(cmd.filter((a) => a.startsWith("query="))).toHaveLength(1);
    const q = cmd.find((a) => a.startsWith("query="))!;

    for (const field of ["reviewThreads", "mergeable", "mergeStateStatus", "statusCheckRollup", "headRefName", "baseRefName", "isCrossRepository"]) {
      expect(q).toContain(field);
    }
  });

  test("a row carries its open bot threads and head branch, however old the threads are", () => {
    const thread = (login: string, type: string, isResolved = false) => ({ isResolved, comments: { nodes: [{ author: { login, __typename: type } }] } });

    const out = JSON.stringify({
      data: {
        nodes: [
            {
              number: 7,
              url: "https://github.com/o/r/pull/7",
              title: "Fix",
              headRefName: "feat/7-x",
              baseRefName: "feat/6-base",
              isCrossRepository: true,
              mergeable: "CONFLICTING",
              repository: { nameWithOwner: "o/r" },
              reviewThreads: { nodes: [thread("copilot-pull-request-reviewer", "Bot"), thread("some-scanner", "Bot"), thread("coderabbitai", "Bot", true), thread("alice", "User")] },
            },
          ],
      },
    });

    expect(rowsFromDetails(out)[0]).toMatchObject({ botThreads: 2, humanThreads: 1, branch: "feat/7-x", base: "feat/6-base", crossRepo: true, mergeable: "CONFLICTING" });
  });
});
