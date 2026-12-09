import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHANGED_MAX, changedFiles } from "../src/git";

const git = (dir: string, ...args: string[]) => Bun.spawnSync(["git", "-C", dir, ...args], { stdout: "pipe", stderr: "pipe" });

function repo(fn: (dir: string) => void) {
  const dir = mkdtempSync(join(tmpdir(), "git-changed-"));

  try {
    git(dir, "init", "-q");
    fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

describe("changedFiles", () => {
  test("a clean worktree lists nothing", () => {
    repo((dir) => expect(changedFiles(dir)).toEqual([]));
  });

  test("lists porcelain lines for new and changed files", () => {
    repo((dir) => {
      mkdirSync(join(dir, "src"));
      writeFileSync(join(dir, "src", "a.ts"), "x");

      expect(changedFiles(dir)).toEqual(["?? src/"]);
    });
  });

  test("keeps the unstaged and staged state of every entry", () => {
    repo((dir) => {
      git(dir, "config", "user.email", "t@example.com");
      git(dir, "config", "user.name", "t");
      writeFileSync(join(dir, "a"), "1");
      git(dir, "add", "a");
      git(dir, "commit", "-qm", "init");
      writeFileSync(join(dir, "a"), "2");
      writeFileSync(join(dir, "b"), "x");
      git(dir, "add", "b");

      expect(changedFiles(dir)).toEqual([" M a", "A  b"]);
    });
  });

  test("keeps trailing whitespace of the last name", () => {
    repo((dir) => {
      writeFileSync(join(dir, "name\xa0"), "x");

      expect(changedFiles(dir)).toEqual(["?? name\xa0"]);
    });
  });

  test("a rename lists once", () => {
    repo((dir) => {
      git(dir, "config", "user.email", "t@example.com");
      git(dir, "config", "user.name", "t");
      writeFileSync(join(dir, "a"), "1\n2\n3\n4\n");
      git(dir, "add", "a");
      git(dir, "commit", "-qm", "init");
      git(dir, "mv", "a", "b");

      expect(changedFiles(dir)).toEqual(["R  b"]);
    });
  });

  test("is cut at the limit", () => {
    repo((dir) => {
      for (let i = 0; i < 5; i++) writeFileSync(join(dir, "f" + i), "x");

      expect(changedFiles(dir, 3)).toHaveLength(3);
      expect(CHANGED_MAX).toBe(50);
    });
  });

  test("a missing folder lists nothing", () => {
    expect(changedFiles("/nonexistent-worktree-path")).toEqual([]);
  });
});
