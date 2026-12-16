import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { HELD_ENV } from "../src/check-queue";
import { registerRepo } from "./helpers/register-repo";

/** The audited commands (`scratch-tree`, `pr reply|resolve`) through the real CLI, against a temp root and a local "remote". */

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
const bare = () => join(root, ".bare", "app.git");
const audits = (ws: string) => readFileSync(join(root, ".overbridge", "history", `${ws}.jsonl`), "utf8").split("\n").filter((l) => l.includes('"kind":"audit"')).map((l) => JSON.parse(l));

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "ws-audit-")));
  root = join(tmp, "workspaces");
  const src = join(tmp, "src");
  sh(["git", "init", "-q", "-b", "main", src], tmp);
  sh(["git", "commit", "-q", "--allow-empty", "-m", "init"], src);
  remote = join(tmp, "remote.git");
  sh(["git", "clone", "-q", "--bare", src, remote], tmp);
  mkdirSync(join(root, ".overbridge"), { recursive: true });
  const rootBefore = process.env.OVERBRIDGE_ROOT;
  process.env.OVERBRIDGE_ROOT = root;

  try {
    registerRepo("app", remote);
  } finally {
    if (rootBefore === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = rootBefore;
  }
  expect(ob(["new", "u1", "-r", "app"]).code).toBe(0);
  expect(ob(["new", "u2", "-r", "app"]).code).toBe(0);
});

afterAll(() => rmSync(tmp, { recursive: true, force: true }));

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
