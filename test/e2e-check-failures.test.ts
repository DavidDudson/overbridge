import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, parseJson, stringField } from "../src/json";
import { root, tmp, ws, useE2e } from "./helpers/e2e";

const failuresFile = (meta: string) => join(meta, "check-failures.json");

/** The stored failures by key, as the Rust `check` writes them. */
const readFailures = (meta: string): Record<string, { tail: string }> => {
  try {
    const parsed = parseJson(readFileSync(failuresFile(meta), "utf8"));

    return isJsonObject(parsed) ? Object.fromEntries(Object.entries(parsed).map(([k, v]) => [k, { tail: isJsonObject(v) ? (stringField(v, "tail") ?? "") : "" }])) : {};
  } catch {
    return {};
  }
};

useE2e({ init: true });

/** The folders, counters and scripts the check failure cache tests share. */
function cacheHarness() {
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
    writeFileSync(file, `echo run >> ${counter()}\necho first-line\necho boom-output >&2\n[ -e ${flag()} ] || exit 1\n`);

    return ["--", "sh", file];
  };

  const check = (args: string[]) => ws(["check", ...args], cq());

  return { cq, counter, flag, runs, setUp, check, name: () => name };
}

describe("check failure cache", () => {
  const { cq, counter, flag, runs, setUp, check, name } = cacheHarness();

  test("an unchanged failing check is replayed with its output tail, not rerun", () => {
    const cmd = setUp("replay");
    const first = check(cmd);
    expect(first.code).toBe(1);
    expect(first.err).toMatch(/overbridge check failed \[\w+\]/);
    expect(runs()).toBe(1);

    const again = check(cmd);
    expect(again.code).toBe(1);
    expect(again.err).toContain("REPLAY of a failure");
    expect(again.err).toContain("boom-output");
    expect(again.err).toMatch(/overbridge check failed \[\w+ unchanged\]/);
    expect(runs()).toBe(1);
  }, 60_000);

  test("--fresh, --force and a changed tree rerun it; a pass clears the failure", () => {
    const cmd = setUp("fresh");
    expect(check(cmd).code).toBe(1);
    expect(check(["--fresh", ...cmd]).code).toBe(1);
    expect(runs()).toBe(2);
    expect(check(["--force", ...cmd]).code).toBe(1);
    expect(runs()).toBe(3);

    writeFileSync(join(cq(), "app", "edited.txt"), "change");
    expect(check(cmd).code).toBe(1);
    expect(runs()).toBe(4);

    writeFileSync(flag(), "");
    const passed = check(["--fresh", ...cmd]);
    expect(passed.code).toBe(0);
    expect(runs()).toBe(5);
    expect(check(cmd).err).toContain("already passed");
  }, 120_000);

  test("a check-inputs command fails again only when those files change", () => {
    const cmd = setUp("inputs");
    const command = `sh ${join(tmp, `flaky-${name()}.sh`)}`;
    writeFileSync(join(cq(), "app", "overbridge.yml"), `shell: env FOO=queued\ncheck-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\ncheck-inputs:\n  "${command}": [watched.txt]\n`);
    writeFileSync(join(cq(), "app", "watched.txt"), "a");
    expect(check(cmd).code).toBe(1);
    writeFileSync(join(cq(), "app", "elsewhere.txt"), "x");
    expect(check(cmd).err).toContain("REPLAY of a failure");
    expect(runs()).toBe(1);
    writeFileSync(join(cq(), "app", "watched.txt"), "b");
    expect(check(cmd).code).toBe(1);
    expect(runs()).toBe(2);
  }, 120_000);

  test("a failed run that changed the tree, or ended on a signal or the time limit, is not cached", () => {
    setUp("uncached");
    const edit = join(tmp, "edit.sh");
    writeFileSync(edit, `echo run >> ${counter()}\necho x >> ${join(cq(), "app", "touched.txt")}\nexit 1\n`);
    const touching = ["--", "sh", edit];
    expect(check(touching).code).toBe(1);
    expect(check(touching).code).toBe(1);
    expect(runs()).toBe(2);

    const kill = join(tmp, "kill.sh");
    writeFileSync(kill, `echo run >> ${counter()}\nkill -9 $$\n`);
    const killed = ["--", "sh", kill];
    expect(check(killed).code).toBe(137);
    expect(check(killed).err).not.toContain("REPLAY of a failure");
    expect(runs()).toBe(4);
  }, 120_000);

  test("a pass drops the stored failure, and --fresh is refused beside --changed", () => {
    const cmd = setUp("cleared");
    expect(check(cmd).code).toBe(1);
    const stored = () => Object.values(readFailures(join(root, ".overbridge"))).filter((f) => f.tail.includes("boom-output")).length;
    expect(stored()).toBeGreaterThan(0);
    const before = stored();
    writeFileSync(flag(), "");
    expect(check(["--fresh", ...cmd]).code).toBe(0);
    expect(existsSync(failuresFile(join(root, ".overbridge")))).toBe(true);
    expect(stored()).toBe(before - 1);
    const refused = check(["--fresh", "--changed"]);
    expect(refused.code).not.toBe(0);
    expect(refused.err).toContain("--fresh applies to a plain check");
  }, 120_000);

  test("a flake that passes on a --fresh rerun is then answered as a pass, never replayed as a failure", () => {
    const cmd = setUp("flake");
    expect(check(cmd).code).toBe(1);
    writeFileSync(flag(), "");
    expect(check(["--fresh", ...cmd]).code).toBe(0);
    rmSync(flag());
    const again = check(cmd);
    expect(again.code).toBe(0);
    expect(again.err).toContain("already passed");
    expect(again.err).not.toContain("REPLAY of a failure");
    expect(runs()).toBe(2);
  }, 120_000);
});
