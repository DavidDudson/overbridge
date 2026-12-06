import { describe, expect, test } from "bun:test";
import { mkdirSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { audit } from "../src/audit";
import { barePath, worktreePath } from "../src/paths";
import { holdersOf, LOCK_MIN_AGE_MS, type LockFacts, repoUnlock, type UnlockDeps, unlockRefusal, worktreeGitdir } from "../src/repo-unlock";
import { withState } from "../src/state";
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

describe("holdersOf relative and named paths", () => {
  test("a relative GIT_DIR or -C is read from the process's cwd", () => {
    expect(holdersOf([git(1, { cwd: TREE, env: { GIT_DIR: ".git" } })], GITDIR, TREE)).toHaveLength(1);
    expect(holdersOf([git(2, { cwd: "/r/ws1", command: "git -C app status" })], GITDIR, TREE)).toHaveLength(1);
    expect(holdersOf([git(3, { cwd: "/r/ws1", command: "git --git-dir=app/.git status" })], GITDIR, TREE)).toHaveLength(1);
    expect(holdersOf([git(4, { cwd: "/elsewhere", command: "git -C ../x status" })], GITDIR, TREE)).toEqual([]);
  });

  test("a relative path with an unknown cwd cannot be placed, so it holds", () => {
    expect(holdersOf([git(1, { cwd: undefined, command: "git -C app status" })], GITDIR, TREE)).toHaveLength(1);
  });

  test("a git run through a wrapper name still counts, and GIT_COMMON_DIR points at the git dir", () => {
    expect(holdersOf([procInfo({ pid: 1, comm: "node", command: "/usr/bin/git status", cwd: TREE })], GITDIR, TREE)).toHaveLength(1);
    expect(holdersOf([procInfo({ pid: 2, comm: "tool", command: "tool", cwd: "/x", env: { GIT_COMMON_DIR: GITDIR } })], GITDIR, TREE)).toHaveLength(1);
  });
});

/** A workspace `ru1` holding repo `app` as a hand-made linked worktree: `.git` file, `<bare>/worktrees/app` and its back-pointer. */
function linked(ws: string) {
  const tree = worktreePath(ws, "app");
  const gitdir = join(barePath("app"), "worktrees", ws);
  mkdirSync(tree, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(tree, ".git"), `gitdir: ${gitdir}\n`);
  writeFileSync(join(gitdir, "gitdir"), join(tree, ".git"));
  withState((s) => {
    s.workspaces[ws] = { created: new Date().toISOString(), repos: { app: { branch: "b" } } };
  });

  return { tree, gitdir, bare: barePath("app") };
}

describe("worktreeGitdir", () => {
  test("accepts a linked worktree whose pointers agree", () => {
    const l = linked("wg1");

    expect(worktreeGitdir(l.bare, l.tree)).toBe(l.gitdir);
  });

  test("refuses .git as a directory, a git dir outside <bare>/worktrees or nested in it, and a missing or foreign back-pointer", () => {
    const l = linked("wg2");
    writeFileSync(join(l.tree, ".git"), "gitdir: /etc\n");
    expect(() => worktreeGitdir(l.bare, l.tree)).toThrow("does not point into");

    const nested = join(l.bare, "worktrees", "wg2", "deep");
    mkdirSync(nested, { recursive: true });
    writeFileSync(join(l.tree, ".git"), `gitdir: ${nested}\n`);
    expect(() => worktreeGitdir(l.bare, l.tree)).toThrow("does not point into");

    writeFileSync(join(l.tree, ".git"), `gitdir: ${l.gitdir}\n`);
    writeFileSync(join(l.gitdir, "gitdir"), "/r/ws9/app/.git");
    expect(() => worktreeGitdir(l.bare, l.tree)).toThrow("does not belong");
    writeFileSync(join(l.gitdir, "gitdir"), "");
    expect(() => worktreeGitdir(l.bare, l.tree)).toThrow("does not belong");

    const dir = linked("wg3");
    writeFileSync(join(dir.tree, ".git"), "");
    expect(() => worktreeGitdir(dir.bare, dir.tree)).toThrow("does not point into");
    mkdirSync(join(dir.tree, "sub", ".git"), { recursive: true });
    expect(() => worktreeGitdir(dir.bare, join(dir.tree, "sub"))).toThrow("not a linked worktree");
  });
});

describe("repoUnlock with injected deps", () => {
  const NOW_MS = Date.now();

  function setup(ws: string, procs: () => ReturnType<UnlockDeps["procs"]>) {
    const l = linked(ws);
    const lock = join(l.gitdir, "index.lock");
    writeFileSync(lock, "");
    utimesSync(lock, new Date(NOW_MS - 300_000), new Date(NOW_MS - 300_000));
    const unlinked: string[] = [];
    const records: string[] = [];

    const deps: UnlockDeps = {
      now: () => NOW_MS,
      procs,
      unlink: (p) => void unlinked.push(p),
      record: (w, action, target, ok, detail) => void records.push(`${action} ${target} ${ok} ${detail ?? ""}`),
    };

    return { l, lock, unlinked, records, deps };
  }

  test("unlinks exactly <gitdir>/index.lock and logs it", () => {
    const s = setup("ri1", () => []);

    expect(repoUnlock("ri1", "app", s.deps)).toContain("removed");
    expect(s.unlinked).toEqual([s.lock]);
    expect(s.records).toEqual(["repo-unlock app/index.lock true removed after 300s"]);
  });

  test("a git that starts between the two process reads stops the unlink", () => {
    let reads = 0;
    const s = setup("ri2", () => (++reads === 1 ? [] : [git(7, { cwd: worktreePath("ri2", "app") })]));

    expect(() => repoUnlock("ri2", "app", s.deps)).toThrow("started in this worktree");
    expect(s.unlinked).toEqual([]);
    expect(s.records[0]).toContain("false");
  });

  test("an unreadable process list, on either read, stops it", () => {
    const first = setup("ri3", () => undefined);

    expect(() => repoUnlock("ri3", "app", first.deps)).toThrow("process list");
    let reads = 0;
    const second = setup("ri4", () => (++reads === 1 ? [] : undefined));

    expect(() => repoUnlock("ri4", "app", second.deps)).toThrow("started in this worktree");
    expect([...first.unlinked, ...second.unlinked]).toEqual([]);
  });

  test("a lock swapped for another file between the reads stops it", () => {
    const s = setup("ri5", () => []);
    let reads = 0;

    s.deps.procs = () => {
      if (++reads === 1) {
        unlinkAndReplace(s.lock);
      }

      return [];
    };

    expect(() => repoUnlock("ri5", "app", s.deps)).toThrow("changed while it was checked");
    expect(s.unlinked).toEqual([]);
  });

  test("a throw from the process list or the unlink is a logged refusal", () => {
    const a = setup("ri6", () => {
      throw new Error("boom");
    });

    expect(() => repoUnlock("ri6", "app", a.deps)).toThrow("process list");
    const b = setup("ri7", () => []);

    b.deps.unlink = () => {
      throw new Error("EACCES");
    };

    expect(() => repoUnlock("ri7", "app", b.deps)).toThrow("EACCES");
    expect(b.records.at(-1)).toContain("false");
  });

  test("a workspace that does not hold the repo, or a symlinked lock, is refused with nothing unlinked", () => {
    const s = setup("ri8", () => []);

    expect(() => repoUnlock("ri8", "other", s.deps)).toThrow("not a repo of ri8");
    unlinkAndReplace(s.lock, true);
    expect(() => repoUnlock("ri8", "app", s.deps)).toThrow("not a plain file");
    expect(s.unlinked).toEqual([]);
  });

  test("audit never throws when the history cannot be written", () => {
    const seen: string[] = [];
    const orig = console.error;
    console.error = (m: string) => void seen.push(m);

    try {
      audit("x", "repo-unlock", "t", true, undefined, () => {
        throw new Error("disk full");
      });
    } finally {
      console.error = orig;
    }

    expect(seen[0]).toContain("audit record not written: disk full");
  });
});

import { rmSync } from "node:fs";

function unlinkAndReplace(lock: string, asSymlink = false) {
  rmSync(lock);

  if (asSymlink) symlinkSync("/etc/hostname", lock);
  else {
    writeFileSync(lock, "other");
    utimesSync(lock, new Date(Date.now() - 400_000), new Date(Date.now() - 400_000));
  }
}
