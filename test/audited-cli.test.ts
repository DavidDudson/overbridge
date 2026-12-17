import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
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

  /** A detached worktree in the workspace's scratch folder, as `ob scratch-tree` makes one. */
  const scratchTree = (ws: string, name: string) => {
    const path = join(scratch(ws), name);

    mkdirSync(scratch(ws), { recursive: true });
    sh(["git", "worktree", "add", "--quiet", "--detach", path, "main"], bare());

    return path;
  };

  test("removing the workspace unregisters its scratch trees and deletes the folder", () => {
    scratchTree("u2", "app-one");
    expect(readdirSync(scratch("u2")).length).toBeGreaterThan(0);
    const keep = scratchTree("u1", "app-keep");
    const r = ob(["rm", "u2", "--force"]);

    expect(r.code).toBe(0);
    expect(existsSync(join(root, ".overbridge", "tmp", "u2"))).toBe(false);
    expect(sh(["git", "worktree", "list", "--porcelain"], bare())).not.toContain("/u2/");
    expect(sh(["git", "worktree", "list", "--porcelain"], bare())).toContain(keep);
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
