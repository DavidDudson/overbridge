import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { root, tmp, ws, useE2e } from "./helpers/e2e";

useE2e({ init: true });

describe("check failure cache", () => {
  const cq = () => join(root, "cq");
  let name = "";
  const counter = () => join(tmp, `runs-${name}`);
  const flag = () => join(tmp, `ok-${name}`);
  const runs = () => (existsSync(counter()) ? readFileSync(counter(), "utf8").split("\n").filter(Boolean).length : 0);

  // each test has its own script, so its failures never match another test's
  const setUp = (id: string) => {
    name = id;

    if (!existsSync(cq())) expect(ws(["new", "cq", "-r", "app"]).code).toBe(0);
    writeFileSync(join(cq(), "app", "overbridge.yml"), "shell: env FOO=queued\ncheck-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\n");
    const file = join(tmp, `flaky-${id}.sh`);
    // fails, saying why, until the flag file exists; the script and flag live outside the worktree, so neither changes its tree
    writeFileSync(file, `echo run >> ${counter()}\necho first-line\necho boom-output >&2\n[ -e ${flag()} ] || exit 3\n`);

    return ["--", "sh", file];
  };

  const check = (args: string[]) => ws(["check", ...args], cq());

  test("an unchanged failing check is replayed with its output tail, not rerun", () => {
    const cmd = setUp("replay");
    const first = check(cmd);
    expect(first.code).toBe(3);
    expect(first.err).toMatch(/overbridge check failed \[\w+\]/);
    expect(runs()).toBe(1);

    const again = check(cmd);
    expect(again.code).toBe(3);
    expect(again.err).toContain("unchanged since last run");
    expect(again.err).toContain("boom-output");
    expect(again.err).toMatch(/overbridge check failed \[\w+ unchanged\]/);
    expect(runs()).toBe(1);
  }, 60_000);

  test("--fresh, --force and a changed tree rerun it; a pass clears the failure", () => {
    const cmd = setUp("fresh");
    expect(check(cmd).code).toBe(3);
    expect(check(["--fresh", ...cmd]).code).toBe(3);
    expect(runs()).toBe(2);
    expect(check(["--force", ...cmd]).code).toBe(3);
    expect(runs()).toBe(3);

    writeFileSync(join(cq(), "app", "edited.txt"), "change");
    expect(check(cmd).code).toBe(3);
    expect(runs()).toBe(4);

    writeFileSync(flag(), "");
    const passed = check(["--fresh", ...cmd]);
    expect(passed.code).toBe(0);
    expect(runs()).toBe(5);
    expect(check(cmd).err).toContain("already passed");
  }, 120_000);

  test("a check-inputs command fails again only when those files change", () => {
    const cmd = setUp("inputs");
    const command = `sh ${join(tmp, `flaky-${name}.sh`)}`;
    writeFileSync(join(cq(), "app", "overbridge.yml"), `shell: env FOO=queued\ncheck-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\ncheck-inputs:\n  "${command}": [watched.txt]\n`);
    writeFileSync(join(cq(), "app", "watched.txt"), "a");
    expect(check(cmd).code).toBe(3);
    writeFileSync(join(cq(), "app", "elsewhere.txt"), "x");
    expect(check(cmd).err).toContain("unchanged since last run");
    expect(runs()).toBe(1);
    writeFileSync(join(cq(), "app", "watched.txt"), "b");
    expect(check(cmd).code).toBe(3);
    expect(runs()).toBe(2);
  }, 120_000);
});
