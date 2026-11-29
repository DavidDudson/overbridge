import { describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { Status, syncMain, type SyncDeps } from "../src/sync-main";
import { gitFixture } from "./helpers/git-fixture";

function setup(layers = 0) {
  const f = gitFixture();
  f.git(["checkout", "-q", "-b", "feat/x"]);
  f.commit("mine.txt", "mine\n");

  const deps = (over: Partial<SyncDeps> = {}): SyncDeps => ({
    git: (a) => f.git(a),
    stackLayers: () => layers,
    inProgress: () => existsSync(join(f.dir, ".git", "MERGE_HEAD")) || existsSync(join(f.dir, ".git", "rebase-merge")),
    ...over,
  });

  /** Land a commit on origin's main from the other clone. */
  const landOnMain = (file: string, text: string) => {
    f.commit(file, text, f.other);
    f.git(["push", "-q", "origin", "HEAD:main"], f.other);
  };

  return { f, deps, landOnMain };
}

describe("syncMain", () => {
  test("a branch with nothing new on the default branch is current", () => {
    const { deps } = setup();
    expect(syncMain("main", false, deps())).toEqual({ status: Status.Current, defaultBranch: "main", behind: 0 });
  });

  test("merges the default branch cleanly, with a merge commit, and never pushes", () => {
    const { f, deps, landOnMain } = setup();
    landOnMain("theirs.txt", "theirs\n");
    const r = syncMain("main", false, deps());
    expect(r).toEqual({ status: Status.Merged, defaultBranch: "main", behind: 1 });
    expect(f.git(["rev-list", "--merges", "--count", "HEAD"]).stdout).toBe("1");
    expect(f.git(["rev-list", "--count", "origin/feat/x..HEAD"]).ok).toBe(false);
  });

  test("--rebase rebases behind a backup branch", () => {
    const { f, deps, landOnMain } = setup();
    landOnMain("theirs.txt", "theirs\n");
    const before = f.git(["rev-parse", "HEAD"]).stdout;
    const r = syncMain("main", true, deps());
    expect(r).toEqual({ status: Status.Rebased, defaultBranch: "main", behind: 1, backup: "feat/x-pre-rebase-backup" });
    expect(f.git(["rev-parse", "feat/x-pre-rebase-backup"]).stdout).toBe(before);
    expect(f.git(["rev-list", "--merges", "--count", "HEAD"]).stdout).toBe("0");
  });

  test("a conflict stops, leaves the merge in place and names the files", () => {
    const { f, deps, landOnMain } = setup();
    f.commit("shared.txt", "mine\n");
    landOnMain("shared.txt", "theirs\n");
    const r = syncMain("main", false, deps());
    expect(r).toMatchObject({ status: Status.Conflict, behind: 1, files: ["shared.txt"] });
    expect(existsSync(join(f.dir, ".git", "MERGE_HEAD"))).toBe(true);
    // a second call refuses while that merge is open
    expect(syncMain("main", false, deps())).toMatchObject({ status: Status.Refused, reason: expect.stringContaining("in progress") });
  });

  test("a rebase conflict keeps the backup in the result", () => {
    const { f, deps, landOnMain } = setup();
    f.commit("shared.txt", "mine\n");
    landOnMain("shared.txt", "theirs\n");
    expect(syncMain("main", true, deps())).toMatchObject({ status: Status.Conflict, files: ["shared.txt"], backup: "feat/x-pre-rebase-backup" });
  });

  test.each([
    ["the default branch", (f: ReturnType<typeof setup>["f"]) => f.git(["checkout", "-q", "main"]), "on the default branch"],
    ["a detached HEAD", (f: ReturnType<typeof setup>["f"]) => f.git(["checkout", "-q", "--detach"]), "detached"],
    ["a dirty tree", (f: ReturnType<typeof setup>["f"]) => (f.commit("mine.txt", "changed\n", f.dir), f.git(["reset", "-q", "HEAD~1"])), "uncommitted"],
  ])("refuses on %s", (_n, arrange, reason) => {
    const { f, deps } = setup();
    arrange(f);
    expect(syncMain("main", false, deps())).toMatchObject({ status: Status.Refused, reason: expect.stringContaining(reason) });
  });

  test("refuses a branch in a gh stack", () => {
    const { deps } = setup(3);
    expect(syncMain("main", false, deps())).toMatchObject({ status: Status.Refused, reason: expect.stringContaining("gh stack sync") });
  });
});
