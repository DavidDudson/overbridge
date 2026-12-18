import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isJsonObject, objectField, parseJson } from "../src/json";
import { HELD_ENV } from "../src/check-queue";
import { initRoot, registerRepo } from "./helpers/register-repo";
<<<<<<< HEAD
import { cliCmd } from "./helpers/e2e";
||||||| f80781c69
=======
import { tsCli } from "./helpers/new-workspace";
>>>>>>> origin/main

let tmp: string;
let root: string;

const env = () => ({
  ...Object.fromEntries(Object.entries(process.env).filter(([key]) => key !== HELD_ENV)),
  OVERBRIDGE_ROOT: root,
  OVERBRIDGE_NAME: "",
  OVERBRIDGE_TAB: "",
  XDG_CACHE_HOME: join(tmp, "cache"),
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@t",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@t",
  GIT_CONFIG_GLOBAL: "/dev/null",
  OVERBRIDGE_AGY_SETTINGS: join(tmp, "agy-settings.json"),
});

function ob(args: string[]) {
<<<<<<< HEAD
  const p = Bun.spawnSync({ cmd: [...cliCmd(), ...args], cwd: tmp, env: env(), stdout: "pipe", stderr: "pipe" });
||||||| f80781c69
  const p = Bun.spawnSync({ cmd: [process.execPath, CLI, ...args], cwd: tmp, env: env(), stdout: "pipe", stderr: "pipe" });
=======
  const p = Bun.spawnSync({ cmd: tsCli(args), cwd: tmp, env: env(), stdout: "pipe", stderr: "pipe" });
>>>>>>> origin/main

  return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
}

function sh(cmd: string[], cwd: string) {
  const p = Bun.spawnSync({ cmd, cwd, env: env(), stdout: "pipe", stderr: "pipe" });

  if (p.exitCode !== 0) {
    throw new Error(`${cmd.join(" ")}: ${p.stderr}`);
  }

  return p.stdout.toString().trim();
}

const statePath = () => join(root, ".overbridge", "state.json");

/** A workspace that state has forgotten: its folder and registered worktree stay behind. */
function orphan(name: string, ...flags: string[]): string {
  expect(ob(["new", name, "-r", "app", ...flags]).code).toBe(0);
  const parsed = parseJson(readFileSync(statePath(), "utf8"));
  const state = isJsonObject(parsed) ? parsed : {};
  const { [name]: _dropped, ...workspaces } = objectField(state, "workspaces") ?? {};
  writeFileSync(statePath(), JSON.stringify({ ...state, workspaces }));

  return join(root, name);
}

const registered = () => sh(["git", "-C", join(root, ".bare", "app.git"), "worktree", "list"], tmp);

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "ob-orphan-")));
  root = join(tmp, "workspaces");
  const src = join(tmp, "src");
  sh(["git", "init", "-q", "-b", "main", src], tmp);
  sh(["git", "commit", "-q", "--allow-empty", "-m", "init"], src);
  const remote = join(tmp, "remote.git");
  sh(["git", "clone", "-q", "--bare", src, remote], tmp);
  initRoot(root);
  registerRepo("app", remote, undefined, root);
});

afterAll(() => rmSync(tmp, { recursive: true, force: true }));

describe("orphan folders", () => {
  test("status does not list an orphan and rm removes it with its worktree", () => {
    const dir = orphan("ENG-9");
    expect(ob(["status", "--all"]).out).not.toContain("ENG-9");
    expect(registered()).toContain(join(dir, "app"));

    const removed = ob(["rm", "ENG-9"]);
    expect(removed.code).toBe(0);
    expect(removed.err).toContain("removed orphan ENG-9 (worktrees: app)");
    expect(existsSync(dir)).toBe(false);
    expect(registered()).not.toContain("ENG-9");
  });

  test("an orphan with uncommitted changes is refused, and removed only with --force", () => {
    const dir = orphan("dirty");
    writeFileSync(join(dir, "app", "wip.txt"), "x");
    const refused = ob(["rm", "dirty"]);
    expect(refused.code).toBe(1);
    expect(refused.err).toContain("orphan dirty has uncommitted changes or unpushed commits in: app");
    expect(existsSync(join(dir, "app", "wip.txt"))).toBe(true);
    expect(ob(["rm", "dirty", "--force"]).code).toBe(0);
    expect(existsSync(dir)).toBe(false);
  });

  test("an orphan with a commit on no remote is refused", () => {
    const dir = orphan("ahead");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "local"], join(dir, "app"));
    expect(ob(["rm", "ahead"]).code).toBe(1);
    expect(ob(["rm", "ahead", "--force"]).code).toBe(0);
  });

  test("an orphan holding a file outside its worktrees is refused", () => {
    const dir = orphan("notes");
    writeFileSync(join(dir, "notes.md"), "keep me");
    const refused = ob(["rm", "notes"]);
    expect(refused.code).toBe(1);
    expect(refused.err).toContain("notes.md");
    expect(ob(["rm", "notes", "--force"]).code).toBe(0);
  });

  test("plans folders in an orphan are generated, not stray", () => {
    const dir = orphan("planned");
    mkdirSync(join(dir, "plans"));
    writeFileSync(join(dir, "plans", "old.md"), "plan");
    mkdirSync(join(dir, ".overbridge-plans"));
    writeFileSync(join(dir, ".overbridge-plans", "p.md"), "plan");
    expect(ob(["rm", "planned"]).code).toBe(0);
  });

  test("an agy orphan's generated files are not stray, and removing it drops agy's trust", () => {
    const dir = orphan("agy-gone", "--agent", "agy");
    const trusted = (): string[] => JSON.parse(readFileSync(join(tmp, "agy-settings.json"), "utf8")).trustedWorkspaces;
    expect(existsSync(join(dir, "AGENTS.md"))).toBe(true);
    expect(trusted()).toContain(dir);
    expect(ob(["rm", "agy-gone"]).code).toBe(0);
    expect(trusted()).not.toContain(dir);
  });

  test("a folder under the root that was never a workspace is not an orphan", () => {
    mkdirSync(join(root, "misc"));
    writeFileSync(join(root, "misc", "file"), "x");
    const refused = ob(["rm", "misc"]);
    expect(refused.code).toBe(1);
    expect(refused.err).toContain("no workspace 'misc'");
    expect(existsSync(join(root, "misc", "file"))).toBe(true);
  });
});
