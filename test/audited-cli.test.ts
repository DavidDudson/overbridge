import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { HELD_ENV } from "../src/check-queue";

/** The audited commands (`repo unlock`, `scratch-tree`, `pr reply|resolve`) through the real CLI, against a temp root and a local "remote". */

const CLI = join(import.meta.dir, "..", "src", "cli.ts");
let tmp: string;
let root: string;
let remote: string;

const env = (name = "") => ({
  ...Object.fromEntries(Object.entries(process.env).filter(([k]) => k !== HELD_ENV)),
  OVERBRIDGE_ROOT: root,
  OVERBRIDGE_NAME: name,
  CLAUDECODE: "",
  XDG_CACHE_HOME: join(tmp, "cache"),
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@t",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@t",
  GIT_CONFIG_GLOBAL: "/dev/null",
});

/** Run the CLI as the agent of workspace `as`, from `cwd`. */
function ob(args: string[], as = "", cwd = tmp) {
  const p = Bun.spawnSync({ cmd: [process.execPath, CLI, ...args], cwd, env: env(as), stdout: "pipe", stderr: "pipe" });

  return { code: p.exitCode, out: p.stdout.toString().trim(), err: p.stderr.toString().trim() };
}

function sh(cmd: string[], cwd: string) {
  const p = Bun.spawnSync({ cmd, cwd, env: env(), stdout: "pipe", stderr: "pipe" });

  if (p.exitCode !== 0) throw new Error(`${cmd.join(" ")}: ${p.stderr}`);

  return p.stdout.toString().trim();
}

const tree = (ws: string) => join(root, ws, "app");
const gitdirOf = (ws: string) => sh(["git", "rev-parse", "--absolute-git-dir"], tree(ws));
const bare = () => join(root, ".bare", "app.git");
const audits = (ws: string) => readFileSync(join(root, ".overbridge", "history", `${ws}.jsonl`), "utf8").split("\n").filter((l) => l.includes('"kind":"audit"')).map((l) => JSON.parse(l));

const readlinkOk = (pid: number) => {
  try {
    return readFileSync(`/proc/${pid}/comm`, "utf8").trim() === "git";
  } catch {
    return false;
  }
};

const old = (file: string, secondsAgo: number) => utimesSync(file, new Date(Date.now() - secondsAgo * 1000), new Date(Date.now() - secondsAgo * 1000));

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "ws-audit-")));
  root = join(tmp, "workspaces");
  const src = join(tmp, "src");
  sh(["git", "init", "-q", "-b", "main", src], tmp);
  sh(["git", "commit", "-q", "--allow-empty", "-m", "init"], src);
  remote = join(tmp, "remote.git");
  sh(["git", "clone", "-q", "--bare", src, remote], tmp);
  expect(ob(["init"]).code).toBe(0);
  expect(ob(["repo", "add", "app", remote]).code).toBe(0);
  expect(ob(["new", "u1", "-r", "app"]).code).toBe(0);
  expect(ob(["new", "u2", "-r", "app"]).code).toBe(0);
});

afterAll(() => rmSync(tmp, { recursive: true, force: true }));

describe("repo unlock", () => {
  test("removes an old index.lock of this workspace's worktree and logs it", () => {
    const lock = join(gitdirOf("u1"), "index.lock");
    writeFileSync(lock, "");
    old(lock, 300);

    const r = ob(["repo", "unlock"], "u1", tree("u1"));

    expect(r.err).toBe("");
    expect(r.code).toBe(0);
    expect(existsSync(lock)).toBe(false);
    expect(audits("u1").at(-1)).toMatchObject({ action: "repo-unlock", target: "app/index.lock", ok: true });
  });

  test("a young lock stays, and the refusal is logged", () => {
    const lock = join(gitdirOf("u1"), "index.lock");
    writeFileSync(lock, "");

    const r = ob(["repo", "unlock", "app"], "u1", tree("u1"));

    expect(r.code).toBe(1);
    expect(r.err).toContain("old");
    expect(existsSync(lock)).toBe(true);
    expect(audits("u1").at(-1)).toMatchObject({ action: "repo-unlock", ok: false });
    rmSync(lock);
  });

  test("nothing to clear is a refusal, not a success", () => {
    expect(ob(["repo", "unlock"], "u1", tree("u1")).err).toContain("nothing to clear");
  });

  test("a symlink named index.lock is never followed or removed", () => {
    const lock = join(gitdirOf("u1"), "index.lock");
    const target = join(tmp, "precious");
    writeFileSync(target, "keep");
    symlinkSync(target, lock);

    expect(ob(["repo", "unlock"], "u1", tree("u1")).code).toBe(1);
    expect(readFileSync(target, "utf8")).toBe("keep");
    rmSync(lock);
  });

  test("a bound workspace cannot unlock another one's worktree from its folder, and an unknown repo is refused", () => {
    const lock = join(gitdirOf("u2"), "index.lock");
    writeFileSync(lock, "");
    old(lock, 300);

    expect(ob(["repo", "unlock"], "u1", tree("u2")).err).toContain("bound to u1");
    expect(ob(["repo", "unlock", "nope"], "u1", tree("u1")).err).toContain("not a repo of u1");
    expect(existsSync(lock)).toBe(true);
    rmSync(lock);
  });

  test("an agent running from outside every workspace cannot borrow another workspace's name; its own scratch folder is fine", () => {
    const lock = join(gitdirOf("u2"), "index.lock");
    writeFileSync(lock, "");
    old(lock, 300);

    const agent = (as: string, cwd: string) => {
      const p = Bun.spawnSync({ cmd: [process.execPath, CLI, "repo", "unlock", "app"], cwd, env: { ...env(as), CLAUDECODE: "1" }, stdout: "pipe", stderr: "pipe" });

      return { code: p.exitCode, err: p.stderr.toString().trim() };
    };

    expect(agent("u2", tmp).err).toContain("outside every workspace");
    expect(existsSync(lock)).toBe(true);
    const own = join(root, ".overbridge", "tmp", "u2");
    mkdirSync(own, { recursive: true });
    expect(agent("u2", own).code).toBe(0);
    expect(existsSync(lock)).toBe(false);
  });

  test.skipIf(process.platform !== "linux")("a live git in the worktree keeps the lock", async () => {
    const lock = join(gitdirOf("u1"), "index.lock");
    writeFileSync(lock, "");
    old(lock, 300);
    const live = Bun.spawn({ cmd: ["git", "cat-file", "--batch"], cwd: tree("u1"), stdin: "pipe", stdout: "ignore", stderr: "ignore" });

    try {
      // wait until the child is a git process in the worktree, not a fixed time
      for (let i = 0; i < 100 && !readlinkOk(live.pid); i++) await Bun.sleep(50);
      const r = ob(["repo", "unlock"], "u1", tree("u1"));

      expect(r.code).toBe(1);
      expect(r.err).toContain(`pid ${live.pid}`);
      expect(existsSync(lock)).toBe(true);
    } finally {
      live.kill();
      await live.exited;
    }

    expect(ob(["repo", "unlock"], "u1", tree("u1")).code).toBe(0);
    expect(existsSync(lock)).toBe(false);
  });

  test("takes no path", () => {
    expect(ob(["repo", "unlock", "app", "/etc/passwd"], "u1", tree("u1")).err).toContain("usage");
  });
});

describe("scratch-tree", () => {
  const scratch = (ws: string) => join(root, ".overbridge", "tmp", ws, "scratch");

  test("makes a detached worktree in the workspace's scratch folder", () => {
    const r = ob(["scratch-tree", "app", "origin/main"], "u1", tree("u1"));

    expect(r.code).toBe(0);
    expect(r.out.startsWith(scratch("u1"))).toBe(true);
    expect(sh(["git", "rev-parse", "HEAD"], r.out)).toBe(sh(["git", "rev-parse", "origin/main"], bare()));
    expect(sh(["git", "branch", "--show-current"], r.out)).toBe("");
    expect(sh(["git", "worktree", "list"], bare())).toContain(r.out);
    expect(audits("u1").at(-1)).toMatchObject({ action: "scratch-tree", ok: true });
    expect(ob(["scratch-tree", "ls"], "u1", tree("u1")).out).toBe(r.out);
  });

  test("refuses an option, a range, an unknown rev and a repo the workspace does not hold", () => {
    for (const rev of ["--help", "main..HEAD", "nope-not-a-rev", "-x"]) {
      expect(ob(["scratch-tree", "app", rev], "u1", tree("u1")).code).toBe(1);
    }

    expect(ob(["scratch-tree", "other", "main"], "u1", tree("u1")).err).toContain("not a repo of u1");
  });

  test("rm removes only a tree directly under this workspace's scratch folder", () => {
    const path = ob(["scratch-tree", "app", "origin/main"], "u1", tree("u1")).out;

    expect(ob(["scratch-tree", "rm", tree("u1")], "u1", tree("u1")).err).toContain("not one of this workspace's scratch trees");
    expect(ob(["scratch-tree", "rm", join(path, "..")], "u1", tree("u1")).code).toBe(1);
    expect(ob(["scratch-tree", "rm", path], "u2", tree("u2")).code).toBe(1);
    expect(existsSync(path)).toBe(true);

    expect(ob(["scratch-tree", "rm", path], "u1", tree("u1")).code).toBe(0);
    expect(existsSync(path)).toBe(false);
    expect(sh(["git", "worktree", "list"], bare())).not.toContain(path);
  });

  test("the number of trees is capped", () => {
    const made: string[] = [];

    for (let i = 0; i < 5; i++) made.push(ob(["scratch-tree", "app", "origin/main"], "u2", tree("u2")).out);
    const over = ob(["scratch-tree", "app", "origin/main"], "u2", tree("u2"));

    expect(over.code).toBe(1);
    expect(over.err).toContain("scratch trees exist");
    expect(new Set(made).size).toBe(5);
  });

  test("a symlinked scratch tree cannot point rm elsewhere", () => {
    const real = ob(["scratch-tree", "app", "origin/main"], "u1", tree("u1")).out;
    const link = join(scratch("u1"), "link");
    symlinkSync(tree("u2"), link);

    expect(ob(["scratch-tree", "rm", link], "u1", tree("u1")).code).toBe(1);
    expect(existsSync(tree("u2"))).toBe(true);
    rmSync(link);
    expect(ob(["scratch-tree", "rm", real], "u1", tree("u1")).code).toBe(0);
  });

  test("a scratch folder that is a symlink is never trusted: nothing is created, listed, removed or dropped through it", () => {
    const victim = ob(["scratch-tree", "app", "origin/main"], "u1", tree("u1")).out;
    const folder = scratch("u1");
    const moved = join(tmp, "moved-scratch");
    renameSync(folder, moved);
    symlinkSync(join(root, "u1"), folder);

    try {
      expect(ob(["scratch-tree", "app", "origin/main"], "u1", tree("u1")).err).toContain("not a plain folder");
      expect(ob(["scratch-tree", "ls"], "u1", tree("u1")).out).toBe("");
      expect(ob(["scratch-tree", "rm", tree("u1")], "u1", tree("u1")).code).toBe(1);
      expect(existsSync(tree("u1"))).toBe(true);
    } finally {
      rmSync(folder);
      renameSync(moved, folder);
    }

    expect(ob(["scratch-tree", "rm", victim], "u1", tree("u1")).code).toBe(0);
  });

  test("removing the workspace unregisters its scratch trees and deletes the folder", () => {
    ob(["scratch-tree", "app", "origin/main"], "u2", tree("u2"));
    expect(readdirSync(scratch("u2")).length).toBeGreaterThan(0);
    const keep = ob(["scratch-tree", "app", "origin/main"], "u1", tree("u1")).out;
    const r = ob(["rm", "u2", "--force"]);

    expect(r.code).toBe(0);
    expect(existsSync(join(root, ".overbridge", "tmp", "u2"))).toBe(false);
    expect(sh(["git", "worktree", "list", "--porcelain"], bare())).not.toContain("/u2/");
    expect(sh(["git", "worktree", "list", "--porcelain"], bare())).toContain(keep);
    expect(ob(["scratch-tree", "rm", keep], "u1", tree("u1")).code).toBe(0);
  });
});

describe("pr reply and resolve", () => {
  test("refuse without a thread id, with a stray body on resolve, and from a review-less shell without a workspace", () => {
    expect(ob(["pr", "reply"], "u1", tree("u1")).err).toContain("usage");
    expect(ob(["pr", "resolve", "PRRT_abc12345", "--body", "x"], "u1", tree("u1")).err).toContain("usage");
    expect(ob(["pr", "reply", "PRRT_abc12345", "--body", "x", "--body-file", "-"], "u1", tree("u1")).err).toContain("usage");
    expect(ob(["pr", "resolve", "PRRT_abc12345"], "", tmp).code).toBe(1);
  });

  test("--body-file outside the workspace is refused and logged without reading it", () => {
    const secret = join(tmp, "secret.txt");
    writeFileSync(secret, "token");
    const r = ob(["pr", "reply", "PRRT_abc12345", "--body-file", secret], "u1", tree("u1"));

    expect(r.code).toBe(1);
    expect(r.err).toContain("must be inside");
  });

  test("a malformed id is refused and logged without calling GitHub", () => {
    const r = ob(["pr", "resolve", "not an id"], "u1", tree("u1"));

    expect(r.err).toContain("thread id");
    expect(audits("u1").at(-1)).toMatchObject({ action: "pr-resolve", ok: false });
  });
});
