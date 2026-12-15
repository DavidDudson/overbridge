import { describe, expect, test } from "bun:test";
import { type BranchFacts, branchStamp, needsStamp, type UniqueMode } from "../src/branch-unique";
import { githubProvider } from "../src/pm/github";
import { jiraProvider } from "../src/pm/jira";
import { defaultConfig, parseConfig } from "../src/project-config";

const facts = (o: Partial<BranchFacts> = {}): BranchFacts => ({ exists: true, openPr: false, mergedPr: false, claimed: false, ahead: 0, ...o });

describe("branchStamp", () => {
  test.each([
    [1_800_000_000_000, "0hv05c"],
    [0, "000000"],
    [59_999, "000000"],
    [60_000, "000001"],
  ])("%d ms -> %s", (ms, stamp) => expect(branchStamp(ms)).toBe(stamp));
});

describe("needsStamp", () => {
  test.each<[string, UniqueMode, BranchFacts, boolean, boolean]>([
    ["free name", "collision", facts({ exists: false }), false, false],
    ["stale branch, nothing ahead", "collision", facts(), false, true],
    ["stale branch, squash-merged under a PR", "collision", facts({ ahead: 40, mergedPr: true }), false, true],
    ["open PR", "collision", facts({ openPr: true, ahead: 3 }), false, false],
    ["claimed", "collision", facts({ claimed: true }), false, false],
    ["commits ahead, no PR", "collision", facts({ ahead: 2 }), false, false],
    ["git cannot tell", "collision", facts({ ahead: undefined }), false, false],
    ["always, free name", "always", facts({ exists: false }), false, true],
    ["always, live branch", "always", facts({ openPr: true }), false, true],
    ["never, stale branch", "never", facts(), false, false],
    ["--unique over never", "never", facts({ exists: false }), true, true],
  ])("%s", (_name, mode, f, force, want) => expect(needsStamp(mode, f, force)).toBe(want));
});

describe("stamped names", () => {
  const gh = githubProvider({ name: "github", project: "acme/app" }, "/w");
  const jira = jiraProvider({ name: "jira", project: "ENG" }, "/w");

  test("github: the stamp follows the slug and the id still names the item", () => {
    const name = gh.branchName({ id: "788", title: "Unique branch names", stamp: "0hv05c" });
    expect(name).toBe("788-unique-branch-names-0hv05c");
    expect(gh.idFromBranch(name)).toBe("788");
  });

  test("jira: the id still names the item", () => {
    const name = jira.branchName({ id: "ENG-12", title: "Unique branch names", stamp: "0hv05c" });
    expect(name).toBe("feat/ENG-12-unique-branch-names-0hv05c");
    expect(jira.idFromBranch(name)).toBe("ENG-12");
  });

  test("a long title is cut so the stamped name is no longer than the plain one", () => {
    const title = "x".repeat(60);
    const plain = gh.branchName({ id: "788", title });
    const stamped = gh.branchName({ id: "788", title, stamp: "0hv05c" });
    expect(stamped.length).toBeLessThanOrEqual(plain.length);
    expect(stamped.endsWith("-0hv05c")).toBe(true);
    expect(stamped).not.toContain("--");
  });
});

describe("branch.unique config", () => {
  test("defaults to collision", () => expect(defaultConfig().branch.unique).toBe("collision"));
  test.each(["collision", "always", "never"])("accepts %s", (mode) => expect(parseConfig(`branch:\n  unique: ${mode}\n`).branch.unique).toBe(mode));
  test("rejects anything else", () => expect(() => parseConfig("branch:\n  unique: sometimes\n")).toThrow("branch.unique"));
});
