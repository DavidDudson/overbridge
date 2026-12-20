import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mapPr } from "../src/pr-batch";
import { ownerRepo } from "../src/repo-slug";
import { withState } from "../src/state";
import { refreshTop } from "../src/top";
import { fakeProvider } from "./helpers/fake-provider";

const URL = "https://github.com/o/r/pull/3";
const REVIEW = { author: { login: "copilot-pull-request-reviewer" }, state: "COMMENTED", submittedAt: "2026-06-01T10:00:00Z", url: `${URL}#r1` };
const RABBIT = { author: { login: "coderabbitai" }, body: "summary", createdAt: "2026-06-01T09:00:00Z", url: `${URL}#c1` };
const CHECK = { name: "build", status: "COMPLETED", conclusion: "SUCCESS", detailsUrl: "https://ci/1" };
const STATUS = { context: "coderabbitai", state: "SUCCESS", targetUrl: "https://rabbit/1" };

/** What `gh pr view --json ...` prints for the PR, and what the threads query prints. */
const viewJson = JSON.stringify({
  url: URL,
  title: "Add dark mode",
  isDraft: false,
  updatedAt: "2026-06-01T11:00:00Z",
  state: "OPEN",
  headRefOid: "abc",
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  statusCheckRollup: [{ __typename: "CheckRun", ...CHECK }, { __typename: "StatusContext", ...STATUS }],
  reviewRequests: [{ __typename: "Bot", login: "copilot-pull-request-reviewer" }],
  latestReviews: [REVIEW],
  comments: [RABBIT],
});

const threadsJson = JSON.stringify({
  data: { repository: { pullRequest: { reviewThreads: { nodes: [
    { isResolved: false, comments: { nodes: [{ author: { login: "coderabbitai" } }] } },
    { isResolved: true, comments: { nodes: [{ author: { login: "coderabbitai" } }] } },
    { isResolved: false, comments: { nodes: [{ author: { login: "someone" } }] } },
  ] } } } },
});

/** The same PR as one node of the batched reply. */
const node = {
  url: URL,
  title: "Add dark mode",
  isDraft: false,
  updatedAt: "2026-06-01T11:00:00Z",
  state: "OPEN",
  headRefOid: "abc",
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  reviewRequests: { nodes: [{ requestedReviewer: { __typename: "Bot", login: "copilot-pull-request-reviewer" } }] },
  latestReviews: { nodes: [REVIEW] },
  comments: { nodes: [RABBIT] },
  reviewThreads: { nodes: JSON.parse(threadsJson).data.repository.pullRequest.reviewThreads.nodes },
  commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { nodes: [{ __typename: "CheckRun", ...CHECK }, { __typename: "StatusContext", ...STATUS }] } } } }] },
};


describe("PR batch mapping", () => {
  test("dates the head push from the first check run on it when that is later than the commit", () => {
    const pushed = (committedDate: string, startedAt: string[]) => mapPr({ ...node, commits: { nodes: [{ commit: { committedDate, statusCheckRollup: { contexts: { nodes: startedAt.map((s) => ({ __typename: "CheckRun", name: "ci", status: "COMPLETED", conclusion: "SUCCESS", startedAt: s })) } } } }] } }).headPushedAt;
    expect(pushed("2026-06-01T10:00:00Z", ["2026-06-04T09:00:00Z", "2026-06-04T08:00:00Z"])).toBe("2026-06-04T08:00:00Z");
    expect(pushed("2026-06-01T10:00:00Z", ["2026-05-30T08:00:00Z"])).toBe("2026-06-01T10:00:00Z");
  });

  test("reads the review decision, empty when none is required, and the human threads", () => {
    expect(mapPr({ ...node, reviewDecision: "CHANGES_REQUESTED" })).toMatchObject({ reviewDecision: "CHANGES_REQUESTED", humanUnresolved: 1 });
    expect(mapPr({ ...node, reviewDecision: null }).reviewDecision).toBe("");
    expect(mapPr({ ...node, commits: { nodes: [{ commit: { committedDate: "2026-06-01T10:00:00Z", statusCheckRollup: null } }] } }).headPushedAt).toBe("2026-06-01T10:00:00Z");
  });
  test("a PR with no commit rollup maps to no checks", () => {
    expect(mapPr({ ...node, commits: { nodes: [{ commit: { statusCheckRollup: null } }] } }).statusCheckRollup).toEqual([]);
  });

  test("Team and deleted-user reviewers", () => {
    const m = mapPr({ ...node, reviewRequests: { nodes: [{ requestedReviewer: { __typename: "Team", name: "core" } }, { requestedReviewer: null }] } });
    expect(m.reviewRequests).toEqual([{ name: "core" }]);
  });

  test("owner/repo from ssh and https remotes", () => {
    expect(ownerRepo("git@github.com:o/r.git")).toBe("o/r");
    expect(ownerRepo("https://github.com/o/r")).toBe("o/r");
    expect(ownerRepo("git@gitlab.com:o/r.git")).toBeUndefined();
  });
});

describe("refreshTop from a batched reply", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  const items = [{ id: "12", title: "Add dark mode", url: "x" }];
  beforeEach(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-prb-")));
    process.env.OVERBRIDGE_ROOT = tmp;

    for (const ws of ["w1", "w2"]) {
      mkdirSync(join(tmp, ws, "r"), { recursive: true });
      writeFileSync(join(tmp, ws, "r", "overbridge.yml"), "version: 1\nproject-management:\n  name: github\n  project: o/r\n");
    }

    withState((s) => {
      s.workspaces.w1 = { created: "now", repos: { r: { branch: "feat/12-dark-mode", pr: 3 } } };
      s.workspaces.w2 = { created: "now", repos: { r: { branch: "feat/13-other", pr: 4 } } };
    });
  });
  afterEach(() => {
    saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    rmSync(tmp, { recursive: true, force: true });
  });
  const strip = ({ at: _at, ...rest }: { at: number }) => rest;

  test("top cache is identical to the per-PR path's for the same PR", () => {
    const perPr = refreshTop("w1", {
      provider: () => fakeProvider(items),
      exec: (cmd) => (cmd[1] === "api" ? threadsJson : viewJson),
    });

    const batched = refreshTop("w1", {
      provider: () => fakeProvider(items),
      exec: () => {
        throw new Error("no gh call expected");
      },
      prefetched: { r: { prs: { 3: mapPr(node) } } },
    });

    expect(JSON.stringify(strip(batched))).toBe(JSON.stringify(strip(perPr)));
    // the fixture exercises a comment count and a reviewer: guard against an empty comparison
    expect(batched.links[1]!.pr!.reviewers).toEqual([
      { name: "Copilot", state: "reviewed", url: `${URL}#r1` },
      { name: "CodeRabbit", state: "comments", detail: "1", url: "https://rabbit/1" },
    ]);
  });

  test("a PR missing from the reply is a problem for that workspace only", () => {
    const prefetched = { r: { prs: { 3: mapPr(node), 4: null } } };
    const run = (ws: string) => refreshTop(ws, { provider: () => fakeProvider(items), exec: () => undefined, prefetched });
    expect(run("w1").message).toBeUndefined();
    expect(run("w2").message).toBe("r: no URL for PR #4");
  });

  test("a PR the reply did not ask for is read directly; stale prs carry the refetch error", () => {
    const asked: string[] = [];

    const cache = refreshTop("w1", { provider: () => fakeProvider(items), exec: (cmd) => { asked.push(cmd.join(" "));

 return cmd[1] === "api" ? threadsJson : viewJson; }, prefetched: { r: { prs: {}, error: "HTTP 502" } } });

    expect(asked.some((c) => c.startsWith("gh pr view 3"))).toBe(true);
    expect(cache.message).toBe("r: HTTP 502");
  });

  test("a failed batch with no earlier reply reads the PR directly", () => {
    const cache = refreshTop("w1", { provider: () => fakeProvider(items), exec: (cmd) => (cmd[1] === "api" ? threadsJson : viewJson), prefetched: { r: { error: "rate limited" } } });
    expect(cache.message).toBeUndefined();
    expect(cache.links[1]!.url).toBe(URL);
  });
});
