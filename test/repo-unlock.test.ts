import { describe, expect, test } from "bun:test";
import { holdersOf, LOCK_MIN_AGE_MS, type LockFacts, unlockRefusal } from "../src/repo-unlock";
import { realpathSync } from "node:fs";
import { listProcInfo, type ProcInfo } from "../src/proc";
import { procInfo } from "./helpers/proc-info";

const GITDIR = "/r/.bare/app.git/worktrees/app";
const TREE = "/r/ws1/app";
const NOW = 10_000_000;

const facts = (o: Partial<LockFacts> = {}): LockFacts => ({ gitdir: GITDIR, worktree: TREE, lock: { regularFile: true, mtimeMs: NOW - LOCK_MIN_AGE_MS - 1 }, now: NOW, procs: [], ...o });
const git = (pid: number, o: Partial<ProcInfo> = {}) => procInfo({ pid, comm: "git", command: "git status", cwd: "/elsewhere", ...o });

describe("unlockRefusal", () => {
  test("an old lock with no git running may go", () => {
    expect(unlockRefusal(facts())).toBeUndefined();
  });

  test("no lock, a lock that is not a plain file, and a young lock are refused", () => {
    expect(unlockRefusal(facts({ lock: undefined }))).toContain("nothing to clear");
    expect(unlockRefusal(facts({ lock: { regularFile: false, mtimeMs: 0 } }))).toContain("not a plain file");
    expect(unlockRefusal(facts({ lock: { regularFile: true, mtimeMs: NOW - LOCK_MIN_AGE_MS + 1 } }))).toContain("only");
  });

  test("exactly 60 s old is old enough", () => {
    expect(unlockRefusal(facts({ lock: { regularFile: true, mtimeMs: NOW - LOCK_MIN_AGE_MS } }))).toBeUndefined();
  });

  test("an unreadable process list fails closed", () => {
    expect(unlockRefusal(facts({ procs: undefined }))).toContain("could not read the process list");
  });

  test("a live git in the worktree names its pid", () => {
    expect(unlockRefusal(facts({ procs: [git(42, { cwd: TREE })] }))).toContain("pid 42");
  });
});

describe("listProcInfo cwd", () => {
  test.skipIf(process.platform !== "linux")("reads a process's working directory only when asked", () => {
    const me = (list: ProcInfo[] | undefined) => list?.find((p) => p.pid === process.pid);

    expect(me(listProcInfo([], true))?.cwd).toBe(realpathSync(process.cwd()));
    expect(me(listProcInfo([]))?.cwd).toBeUndefined();
  });
});

describe("holdersOf", () => {
  test("a git whose cwd is in the worktree or the git dir holds it, including a subfolder", () => {
    expect(holdersOf([git(1, { cwd: TREE }), git(2, { cwd: `${TREE}/src/deep` }), git(3, { cwd: GITDIR })], GITDIR, TREE).map((p) => p.pid)).toEqual([1, 2, 3]);
  });

  test("a git elsewhere does not, nor does a sibling folder with the same prefix", () => {
    expect(holdersOf([git(1), git(2, { cwd: "/r/ws1/app-other" })], GITDIR, TREE)).toEqual([]);
  });

  test("a git whose cwd is unknown holds it (fail closed)", () => {
    expect(holdersOf([git(1, { cwd: undefined })], GITDIR, TREE)).toHaveLength(1);
  });

  test("a git that names the worktree on its command line holds it", () => {
    expect(holdersOf([git(1, { command: `git -C ${TREE} status` })], GITDIR, TREE)).toHaveLength(1);
  });

  test("any process with GIT_DIR, GIT_INDEX_FILE or GIT_WORK_TREE inside holds it", () => {
    const p = (name: string, value: string) => procInfo({ pid: 9, comm: "lazygit", command: "lazygit", cwd: "/x", env: { [name]: value } });

    expect(holdersOf([p("GIT_DIR", GITDIR)], GITDIR, TREE)).toHaveLength(1);
    expect(holdersOf([p("GIT_INDEX_FILE", `${GITDIR}/index`)], GITDIR, TREE)).toHaveLength(1);
    expect(holdersOf([p("GIT_WORK_TREE", TREE)], GITDIR, TREE)).toHaveLength(1);
    expect(holdersOf([p("GIT_DIR", "/other/.git")], GITDIR, TREE)).toHaveLength(0);
  });

  test("a shell or an agent sitting in the worktree is not git and does not block", () => {
    expect(holdersOf([procInfo({ pid: 1, comm: "claude", command: "claude", cwd: TREE })], GITDIR, TREE)).toEqual([]);
  });

  test("git-* helpers count as git", () => {
    expect(holdersOf([git(1, { comm: "git-remote-https", command: "/usr/lib/git-core/git-remote-https origin", cwd: TREE })], GITDIR, TREE)).toHaveLength(1);
  });
});
