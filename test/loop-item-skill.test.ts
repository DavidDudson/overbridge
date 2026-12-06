import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const root = join(import.meta.dir, "..");
const skill = readFileSync(join(root, "plugin/skills/loop-item/SKILL.md"), "utf8");

describe("loop-item is the only item entry point", () => {
  test("the start-item skill is gone and nothing refers to it", () => {
    expect(existsSync(join(root, "plugin/skills/start-item"))).toBe(false);
    // exit 1 is "no match"
    const hits = spawnSync("git", ["grep", "-l", "-i", "start-item", "--", "src", "plugin", "plugin-review", "README.md", "docs"], { cwd: root, encoding: "utf8" });
    expect(hits.stdout.trim()).toBe("");
  });
});

describe("loop-item skill", () => {
  test("always gates on plan approval and continues into the work", () => {
    expect(skill).toContain("## 5. Plan mode (STOP: the user approves)");
    expect(skill).toContain("in every mode");
    expect(skill).toContain("never end the turn once it is");
    expect(skill).not.toContain("without entering plan mode");
    expect(skill).not.toContain("not for plan approval");
  });

  test("has a full and a stop-before-PR mode, picked by --no-pr, --pr or loop.pr", () => {
    expect(skill).toContain("--no-pr");
    expect(skill).toContain("--pr");
    expect(skill).toContain("loop.pr");
    expect(skill).toContain("stop before PR");
    expect(skill).toContain("## 8. Ship (full mode only)");
  });
});
