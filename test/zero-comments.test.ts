import { describe, expect, test } from "bun:test";
import { ignoresComments, zeroCommentsForRepos, zeroCommentsOf, zeroCommentsSection } from "../src/zero-comments";

describe("zeroCommentsOf", () => {
  test("a workspace's own setting wins over the repo's", () => {
    expect(zeroCommentsOf({ zeroComments: false }, true)).toBe(false);
    expect(zeroCommentsOf({ zeroComments: true }, false)).toBe(true);
  });

  test("an unset workspace follows the repo", () => {
    expect(zeroCommentsOf({}, true)).toBe(true);
    expect(zeroCommentsOf(undefined, false)).toBe(false);
  });

  test("a workspace of several repos is on when any repo is, unless it says otherwise", () => {
    expect(zeroCommentsForRepos({}, [false, true])).toBe(true);
    expect(zeroCommentsForRepos({}, [false, false])).toBe(false);
    expect(zeroCommentsForRepos({}, [])).toBe(false);
    expect(zeroCommentsForRepos({ zeroComments: false }, [true])).toBe(false);
  });
});

describe("zeroCommentsSection", () => {
  test("is empty when the mode is off", () => {
    expect(zeroCommentsSection(false)).toBe("");
  });

  test("states the rules when on", () => {
    const text = zeroCommentsSection(true);
    expect(text).toContain("## Zero-comments mode");
    expect(text).toContain("no commented-out code");
    expect(text).toContain("README or docs edits");
    expect(text).toContain("Generated files and licence headers are exempt");
  });
});

describe("ignoresComments", () => {
  const table: [string, boolean, boolean, boolean][] = [
    ["zero-comments mode, nothing proposed", true, false, true],
    ["zero-comments mode while comments are proposed", true, true, false],
    ["mode off", false, false, false],
    ["mode off with comments proposed", false, true, false],
  ];

  for (const [name, zero, proposing, want] of table) test(name, () => expect(ignoresComments(zero, proposing)).toBe(want));
});
