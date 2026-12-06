import { describe, expect, test } from "bun:test";
import { check, type HookInput } from "../src/guard";
import { bulkCommand, ghNudge, ghReads, loopNumbers, type NudgeDeps, type NudgeState } from "../src/gh-nudge";
import { ghWrites } from "../src/gh-writes";
import { shellView } from "../src/shell-view";

const store = () => {
  let state: NudgeState | undefined;
  const t = { now: 1_000_000 };
  const deps: NudgeDeps = { load: () => state, save: (s) => void (state = s), now: () => t.now, windowMs: 120_000 };

  return { deps, t };
};

const nudge = (cmd: string, d: NudgeDeps) => ghNudge(shellView(cmd), cmd, d);

describe("reading a command", () => {
  test("finds each per-item read with its number and repo", () => {
    const reads = ghReads(shellView("gh issue view 2818 --repo o/r --json number,title,state && gh pr view #12 -R o/r --json mergeable"));

    expect(reads.map((r) => [r.kind, r.numbers, r.repo, r.state])).toEqual([
      ["issue view", [2818], "o/r", false],
      ["pr view", [12], "o/r", true],
    ]);
  });

  test("a url names its number; list flags are read", () => {
    expect(ghReads("gh issue view https://github.com/o/r/issues/44")[0]!.numbers).toEqual([44]);
    const list = ghReads('gh pr list --head feat/x --head feat/y --repo o/r', 'gh pr list --head feat/x --head feat/y --repo o/r')[0]!;

    expect(list.heads).toEqual(["feat/x", "feat/y"]);
    expect(ghReads("gh pr list --search 'a OR b'", "gh pr list --search 'a OR b'")[0]!.search).toBe("a OR b");
  });

  test("loop lists give their numbers", () => {
    expect(loopNumbers("for n in 2818 2819 #2820; do gh issue view $n; done")).toEqual([2818, 2819, 2820]);
    expect(loopNumbers("for n in {5..8}; do x; done")).toEqual([5, 6, 7, 8]);
    expect(loopNumbers("for n in $(seq 3 5); do x; done")).toEqual([3, 4, 5]);
  });

  test("writes, --web and --comments are not reads", () => {
    for (const c of ["gh pr create --title x", "gh pr comment 5 --body hi", "gh issue close 4", "gh pr view 5 --web", "gh issue view 5 --comments", "gh pr merge 5"]) expect(ghReads(shellView(c))).toEqual([]);
  });
});

describe("loops and chains are refused with the exact command", () => {
  test("a for loop", () => {
    const { deps } = store();
    const reason = nudge("for n in 2818 2819 2820; do gh issue view $n --repo o/r --json number,title,state; done", deps);

    expect(reason).toContain("in a loop");
    expect(reason).toContain("overbridge gh issues 2818 2819 2820 --repo o/r");
  });

  test("xargs and a while-read loop", () => {
    const { deps } = store();

    expect(nudge("echo 1 2 3 | xargs -n1 gh pr view --json state", deps)).toContain("overbridge gh issues <n>...");
    expect(nudge("cat nums | while read n; do gh issue view $n; done", deps)).toContain("in a loop");
  });

  test("a chain of views in one command, and inside bash -c", () => {
    const { deps } = store();
    const reason = nudge("gh issue view 1 --repo o/r && gh issue view 2 --repo o/r; gh issue view 3 --repo o/r", deps);

    expect(reason).toContain("called 3 times");
    expect(reason).toContain("overbridge gh issues 1 2 3 --repo o/r");
    expect(nudge("bash -c 'gh issue view 1; gh issue view 2'", deps)).toContain("overbridge gh issues 1 2");
  });

  test("a loop of PR state reads suggests pr-state", () => {
    const { deps } = store();

    expect(nudge("for n in 5 6; do gh pr view $n --json mergeable,mergeStateStatus; done", deps)).toContain("overbridge gh pr-state 5 6");
  });

  test("a loop is refused every time: it is clearly redundant", () => {
    const { deps } = store();
    const cmd = "for n in 1 2; do gh issue view $n; done";

    expect(nudge(cmd, deps)).toBeDefined();
    expect(nudge(cmd, deps)).toBeDefined();
  });
});

describe("sequential calls are nudged once", () => {
  test("a single call goes through and is recorded", () => {
    const { deps } = store();

    expect(nudge("gh issue view 7 --repo o/r --json title", deps)).toBeUndefined();
  });

  test("a second of the same kind inside the window gets the bulk command, the retry passes", () => {
    const { deps, t } = store();

    expect(nudge("gh issue view 2818 --repo o/r --json title", deps)).toBeUndefined();
    t.now += 10_000;
    const reason = nudge("gh issue view 2819 --repo o/r --json title", deps);

    expect(reason).toContain("a second gh issue view within 120s");
    expect(reason).toContain("overbridge gh issues 2818 2819 --repo o/r");
    expect(nudge("gh issue view 2819 --repo o/r --json title", deps)).toBeUndefined();
    expect(nudge("gh issue view 2820 --repo o/r --json title", deps)).toBeUndefined();
  });

  test("outside the window nothing is said", () => {
    const { deps, t } = store();
    nudge("gh issue view 1", deps);
    t.now += 121_000;

    expect(nudge("gh issue view 2", deps)).toBeUndefined();
  });

  test("another kind, or another repo, is not a repeat", () => {
    const { deps } = store();
    nudge("gh issue view 1 --repo o/a", deps);

    expect(nudge("gh pr view 1 --repo o/a", deps)).toBeUndefined();
    expect(nudge("gh issue view 1 --repo o/b", deps)).toBeUndefined();
  });

  test("a second pr list names its heads or search", () => {
    const { deps } = store();
    nudge('gh pr list --search "2818 OR 2819" --repo o/r', deps);
    const reason = nudge('gh pr list --search "2820" --repo o/r', deps);

    expect(reason).toContain("overbridge gh prs --search");
  });

  test("gh writes are never touched, however often they run", () => {
    const { deps } = store();

    for (let i = 0; i < 4; i++) expect(nudge("gh pr comment 5 --body hi && gh pr edit 5 --add-label x", deps)).toBeUndefined();
  });

  test("a pr checks suggestion is the existing command", () => {
    expect(bulkCommand(ghReads("gh pr checks 77"))).toBe("overbridge pr-checks --pr 77");
  });
});

describe("through the guard", () => {
  const ctx = { root: "/w", ws: "ws1", home: "/home/u" };
  const bash = (command: string): HookInput => ({ cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command } });

  test("blocks a loop with the bulk command and leaves a lone read alone", () => {
    const { deps } = store();
    const ghNudgeFn = (view: string, raw: string) => ghNudge(view, raw, deps);

    expect(check(bash("gh issue view 12 --repo o/r --json title"), { ...ctx, ghNudge: ghNudgeFn })).toBeUndefined();
    expect(check(bash("for n in 1 2; do gh issue view $n; done"), { ...ctx, ghNudge: ghNudgeFn })).toContain("overbridge gh issues 1 2");
  });

  test("with no nudge configured nothing changes", () => {
    expect(check(bash("for n in 1 2; do gh issue view $n; done"), ctx)).toBeUndefined();
  });

  test("a call another rule blocks is not recorded as a read", () => {
    const { deps } = store();
    const ghNudgeFn = (view: string, raw: string) => ghNudge(view, raw, deps);

    expect(check(bash("git switch main && gh issue view 1"), { ...ctx, ghNudge: ghNudgeFn })).toBeDefined();
    expect(check(bash("gh issue view 2"), { ...ctx, ghNudge: ghNudgeFn })).toBeUndefined();
  });

  test("a commit message that mentions gh is data, not a read", () => {
    const { deps } = store();
    const ghNudgeFn = (view: string, raw: string) => ghNudge(view, raw, deps);

    expect(check(bash('git commit -m "use gh issue view 1; gh issue view 2"'), { ...ctx, ghNudge: ghNudgeFn })).toBeUndefined();
    expect(check(bash('echo "gh issue view 1 && gh issue view 2"'), { ...ctx, ghNudge: ghNudgeFn })).toBeUndefined();
  });
});

describe("what a write changes", () => {
  test("names the numbers of an item write", () => {
    expect(ghWrites("gh pr edit 12 --add-label x")).toEqual({ numbers: [12] });
    expect(ghWrites("gh issue close 4 && gh pr comment 5 --body x")).toEqual({ numbers: [4, 5] });
  });

  test("a push, a create or an API write marks the repo's open PRs", () => {
    expect(ghWrites("git push origin HEAD")).toEqual({ numbers: [] });
    expect(ghWrites("gh pr create --title x")).toEqual({ numbers: [] });
    expect(ghWrites("gh api -X PATCH repos/o/r/pulls/5 -f title=x")).toEqual({ numbers: [] });
    expect(ghWrites("gh stack submit")).toEqual({ numbers: [] });
  });

  test("a read is not a write", () => {
    expect(ghWrites("gh pr view 12 --json state")).toBeUndefined();
    expect(ghWrites("gh api repos/o/r/issues/1")).toBeUndefined();
    expect(ghWrites("git pull")).toBeUndefined();
  });
});
