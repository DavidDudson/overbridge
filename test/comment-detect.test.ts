import { describe, expect, test } from "bun:test";
import { addedComments, familyOf, isDocsPath } from "../src/comment-detect";

const patch = (...lines: string[]) => ["@@ -1,2 +1," + (2 + lines.length) + " @@", " keep", ...lines.map((l) => "+" + l), " tail", ""].join("\n");

describe("addedComments", () => {
  test("slash family: line, block and doc comments", () => {
    const r = addedComments("src/a.ts", patch("// note", "const x = 1;", "/** doc */", "/*", " * open", " */"));

    expect(r.comments.map((c) => c.text)).toEqual(["// note", "/** doc */", "/*", "* open", "*/"]);
    expect(r.docs).toBe(false);
  });

  test("hash family", () => {
    expect(addedComments("a.py", patch("# why", "x = 1")).comments).toHaveLength(1);
    expect(addedComments("ci.yml", patch("# why", "a: 1")).comments).toHaveLength(1);
  });

  test("html family, single and multi line", () => {
    expect(addedComments("a.html", patch("<!-- one -->", "<p>x</p>")).comments).toHaveLength(1);
    expect(addedComments("a.html", patch("<!-- open", "still", "-->", "<p>x</p>")).comments).toHaveLength(3);
  });

  test("dashes family", () => {
    expect(addedComments("q.sql", patch("-- why", "select 1;")).comments).toHaveLength(1);
  });

  test("code with no comment, and removed or context lines, are ignored", () => {
    expect(addedComments("a.ts", patch("const x = 1;")).comments).toEqual([]);
    expect(addedComments("a.ts", ["@@ -1,2 +1,1 @@", "-// gone", " // context"].join("\n")).comments).toEqual([]);
  });

  test("line numbers follow the hunk", () => {
    expect(addedComments("a.ts", patch("// x")).comments[0]?.line).toBe(2);
  });

  test("shebangs and pragmas are not comments", () => {
    expect(addedComments("a.sh", "@@ -0,0 +1,2 @@\n+#!/bin/sh\n+echo hi\n").comments).toEqual([]);
    expect(addedComments("a.ts", patch("// @ts-expect-error", "// eslint-disable-next-line")).comments).toEqual([]);
  });

  test("generated paths and markers are exempt", () => {
    expect(addedComments("pnpm-lock.yaml", patch("# x")).comments).toEqual([]);
    expect(addedComments("src/gen.ts", "@@ -0,0 +1,2 @@\n+// @generated\n+// more\n").comments).toEqual([]);
  });

  test("licence headers are exempt", () => {
    expect(addedComments("a.ts", "@@ -0,0 +1,3 @@\n+// SPDX-License-Identifier: MIT\n+// Copyright 2026\n+export {};\n").comments).toEqual([]);
  });

  test("an unknown extension has no comment family", () => {
    expect(familyOf("a.xyz")).toBeUndefined();
    expect(addedComments("a.xyz", patch("// x")).comments).toEqual([]);
  });

  test("README and docs edits are flagged as docs, not as comments", () => {
    const r = addedComments("README.md", patch("<!-- hidden -->", "text"));

    expect(r.docs).toBe(true);
    expect(r.comments).toEqual([]);
    expect(isDocsPath("docs/a/b.txt")).toBe(true);
    expect(isDocsPath("src/readme-parser.ts")).toBe(false);
  });
});
