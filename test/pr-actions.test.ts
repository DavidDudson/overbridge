import { describe, expect, test } from "bun:test";
import { mergeFlag, mergePr, rerunFailed, setAutoMerge, setReady, updateBranch } from "../src/pr-actions";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const bad = (stderr: string): RunResult => ({ ok: false, code: 1, stdout: "", stderr });

const recorder = (reply: (cmd: string[]) => RunResult) => {
  const calls: string[] = [];

  return { calls, exec: (cmd: string[], cwd: string) => (calls.push(`${cwd}: ${cmd.join(" ")}`), reply(cmd)) };
};

describe("setReady", () => {
  test("marks a lone PR ready, or back to draft with --undo", () => {
    const r = recorder(() => ok());
    expect(setReady({ dir: "/d", number: 7, stack: [] }, true, r.exec)).toBe("PR #7 ready for review");
    expect(setReady({ dir: "/d", number: 7, stack: [] }, false, r.exec)).toBe("PR #7 back to draft");
    expect(r.calls).toEqual(["/d: gh pr ready 7", "/d: gh pr ready --undo 7"]);
  });

  test("a stack flips every layer, stopping at the first error", () => {
    const r = recorder((cmd) => (cmd.includes("6") ? bad("boom\nmore") : ok()));
    expect(setReady({ dir: "/d", number: 7, stack: [5, 6, 7] }, true, r.exec)).toBe("PR #6: boom");
    expect(r.calls).toHaveLength(2);
    expect(setReady({ dir: "/d", number: 7, stack: [5, 7] }, true, recorder(() => ok()).exec)).toBe("2 PRs ready for review");
  });
});

describe("mergePr", () => {
  test("picks the first merge method the repo allows", () => {
    expect(mergeFlag({ squashMergeAllowed: true, mergeCommitAllowed: true })).toBe("--squash");
    expect(mergeFlag({ mergeCommitAllowed: true, rebaseMergeAllowed: true })).toBe("--merge");
    expect(mergeFlag({ rebaseMergeAllowed: true })).toBe("--rebase");
    expect(mergeFlag({})).toBeUndefined();
  });

  test("merges a lone PR with the allowed method and leaves its branch", () => {
    const r = recorder((cmd) => (cmd[1] === "repo" ? ok('{"squashMergeAllowed":true}') : ok()));
    expect(mergePr({ dir: "/d", number: 7, stack: [] }, r.exec)).toBe("merged PR #7");
    expect(r.calls.at(-1)).toBe("/d: gh pr merge 7 --squash");
  });

  test("reports gh's first error line, or an unreadable repo", () => {
    const r = recorder((cmd) => (cmd[1] === "repo" ? ok('{"mergeCommitAllowed":true}') : bad("not mergeable\nx")));
    expect(mergePr({ dir: "/d", number: 7, stack: [] }, r.exec)).toBe("PR #7: not mergeable");
    expect(mergePr({ dir: "/d", number: 7, stack: [] }, recorder(() => ok("nope")).exec)).toContain("could not tell");
  });

  test("a stack merges atomically through gh stack", () => {
    const r = recorder(() => ok());
    expect(mergePr({ dir: "/d", number: 7, stack: [6, 7] }, r.exec)).toBe("merged a stack of 2 PRs");
    expect(r.calls).toEqual(["/d: gh stack merge --yes"]);
  });
});

describe("a target with no worktree", () => {
  const target = { dir: "/d", number: 7, stack: [], repo: "o/r" };

  test("every gh call names the repo", () => {
    const r = recorder((cmd) => (cmd[1] === "repo" ? ok('{"squashMergeAllowed":true}') : ok()));
    expect(setReady(target, true, r.exec)).toBe("PR #7 ready for review");
    expect(mergePr(target, r.exec)).toBe("merged PR #7");
    expect(r.calls).toEqual(["/d: gh pr ready 7 -R o/r", "/d: gh repo view o/r --json squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed", "/d: gh pr merge 7 --squash -R o/r"]);
  });

  test("auto-merge uses the allowed method with --auto, and turns off with --disable-auto", () => {
    const r = recorder((cmd) => (cmd[1] === "repo" ? ok('{"mergeCommitAllowed":true}') : ok()));
    expect(setAutoMerge({ ...target, repo: "o/auto" }, true, r.exec)).toBe("PR #7: auto-merge on");
    expect(setAutoMerge(target, false, r.exec)).toBe("PR #7: auto-merge off");
    expect(r.calls.at(-2)).toBe("/d: gh pr merge 7 --merge --auto -R o/auto");
    expect(r.calls.at(-1)).toBe("/d: gh pr merge 7 --disable-auto -R o/r");
  });

  test("update branch reports gh's first error line", () => {
    expect(updateBranch(target, recorder(() => ok()).exec)).toBe("PR #7: branch updated");
    expect(updateBranch(target, recorder(() => bad("conflict\nx")).exec)).toBe("PR #7: conflict");
  });

  test("rerun finds the failed workflow runs of the head commit and reruns only those", () => {
    const r = recorder((cmd) => (cmd[2] === "list" ? ok('[{"databaseId":1,"conclusion":"success"},{"databaseId":2,"conclusion":"failure"},{"databaseId":3,"conclusion":"failure"}]') : ok()));
    expect(rerunFailed(target, "abc", r.exec)).toBe("PR #7: rerunning 2 failed runs");
    expect(r.calls).toEqual(["/d: gh run list -R o/r --commit abc --json databaseId,conclusion --limit 30", "/d: gh run rerun 2 --failed -R o/r", "/d: gh run rerun 3 --failed -R o/r"]);
  });

  test("rerun says so when nothing failed, the list is unreadable, or there is no repo", () => {
    expect(rerunFailed(target, "abc", recorder(() => ok("[]")).exec)).toBe("PR #7: no failed workflow run to rerun");
    expect(rerunFailed(target, "abc", recorder(() => ok("nope")).exec)).toBe("PR #7: could not read the workflow runs");
    expect(rerunFailed({ dir: "/d", number: 7, stack: [] }, "abc", recorder(() => ok()).exec)).toBe("PR #7: no repo to rerun in");
  });
});
