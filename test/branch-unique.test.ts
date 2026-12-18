import { describe, expect, test } from "bun:test";
import { githubProvider } from "../src/pm/github";
import { jiraProvider } from "../src/pm/jira";
import { defaultConfig, parseConfig } from "../src/project-config";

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
