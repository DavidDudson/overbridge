import { describe, expect, test } from "bun:test";
import { loadRootLayers, parseConfig, resolveConfig } from "../src/project-config";
import { errorMessage, type JsonObject } from "../src/util";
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

describe("agent.zero-comments in overbridge.yml", () => {
  const err = (yaml: string): string => {
    try {
      parseConfig(yaml, "overbridge.yml");
    } catch (e) {
      return errorMessage(e);
    }

    throw new Error("expected parseConfig to throw");
  };

  test("is off by default", () => {
    expect(parseConfig("").agent.zeroComments).toBe(false);
    expect(parseConfig("agent: ~\n").agent.zeroComments).toBe(false);
  });

  test("parses true and false", () => {
    expect(parseConfig("agent:\n  zero-comments: true\n").agent.zeroComments).toBe(true);
    expect(parseConfig("agent:\n  zero-comments: false\n").agent.zeroComments).toBe(false);
  });

  test("must be a boolean, and agent a mapping with known keys", () => {
    expect(err("agent:\n  zero-comments: yes please\n")).toContain("agent.zero-comments: expected true or false");
    expect(err("agent: on\n")).toContain("agent: expected a mapping with zero-comments");
    expect(err("agent:\n  zero-comment: true\n")).toContain("agent.zero-comment: unknown key, did you mean 'zero-comments'?");
  });
});

describe("agent.zero-comments layering", () => {
  const layers = (defaults: JsonObject, repos: Record<string, JsonObject> = {}) => ({ ...loadRootLayers(), defaults, repos });

  test("the root defaults set it for every repo", () => {
    expect(resolveConfig(undefined, "app", "overbridge.yml", layers({ agent: { "zero-comments": true } })).agent.zeroComments).toBe(true);
  });

  test("the repo file overrides the root default, and repos.<name> overrides the file", () => {
    const on = layers({ agent: { "zero-comments": true } });
    expect(resolveConfig({ agent: { "zero-comments": false } }, "app", "overbridge.yml", on).agent.zeroComments).toBe(false);
    expect(resolveConfig({ agent: { "zero-comments": false } }, "app", "overbridge.yml", layers({}, { app: { agent: { "zero-comments": true } } })).agent.zeroComments).toBe(true);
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
