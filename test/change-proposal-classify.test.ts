import { describe, expect, test } from "bun:test";
import { classify, Kind, parsePatch, reversed } from "../src/change-proposal-classify";

const patch = (file: string, ...body: string[]) => [`--- a/${file}`, `+++ b/${file}`, ...body, ""].join("\n");

describe("classify", () => {
  test("agent rules", () => {
    for (const f of ["CLAUDE.md", "sub/AGENTS.md", ".claude/settings.json", "plugin/skills/ship-pr/SKILL.md", ".github/copilot-instructions.md", ".cursorrules"]) {
      expect(classify(f, patch(f, "@@ -1 +1 @@", "-a", "+b"))).toBe(Kind.Rules);
    }
  });

  test("docs and markdown", () => {
    expect(classify("README.md", patch("README.md", "@@ -1 +1 @@", "-a", "+b"))).toBe(Kind.Docs);
    expect(classify("docs/guide.md", patch("docs/guide.md", "@@ -1 +1 @@", "-a", "+b"))).toBe(Kind.Docs);
    expect(classify("notes/design.md", patch("notes/design.md", "@@ -1 +1 @@", "-a", "+b"))).toBe(Kind.Markdown);
  });

  test("a change of comment lines only is comments", () => {
    const d = patch("src/a.ts", "@@ -1,3 +1,4 @@", " const a = 1;", "+// why a is one", " const b = 2;", " const c = 3;");

    expect(classify("src/a.ts", d)).toBe(Kind.Comments);
  });

  test("rewording a comment, removed and added, is comments", () => {
    expect(classify("src/a.ts", patch("src/a.ts", "@@ -1,2 +1,2 @@", "-// old", "+// new", " code();"))).toBe(Kind.Comments);
  });

  test("a comment beside a code change is code", () => {
    expect(classify("src/a.ts", patch("src/a.ts", "@@ -1,2 +1,3 @@", "+// why", "+const x = 1;", " code();"))).toBe(Kind.Code);
  });

  test("deleting code is code even when the added line is a comment", () => {
    expect(classify("src/a.ts", patch("src/a.ts", "@@ -1,2 +1,2 @@", "-const x = 1;", "+// gone", " code();"))).toBe(Kind.Code);
  });

  test("a directive is not a comment, and an unknown file type is code", () => {
    expect(classify("src/a.ts", patch("src/a.ts", "@@ -1 +1,2 @@", "+// @ts-ignore", " code();"))).toBe(Kind.Code);
    expect(classify("data.bin", patch("data.bin", "@@ -1 +1,2 @@", "+// hi", " x"))).toBe(Kind.Code);
  });

  test("a hash comment in a shell script and a multi-line block", () => {
    expect(classify("run.sh", patch("run.sh", "@@ -1,2 +1,3 @@", " set -e", "+# keep going on error", " echo hi"))).toBe(Kind.Comments);
    expect(classify("src/a.ts", patch("src/a.ts", "@@ -1,2 +1,5 @@", "+/*", "+ * why", "+ */", " a();", " b();"))).toBe(Kind.Comments);
  });
});

describe("parsePatch", () => {
  test("names the file, numbers the lines and finds the first change", () => {
    const p = parsePatch(patch("a/b.md", "@@ -4,3 +4,4 @@", " one", " two", "+three", " four"));

    expect(p).toMatchObject({ ok: true, value: { file: "a/b.md", created: false, firstChange: 6 } });
  });

  test("a new file", () => {
    expect(parsePatch("--- /dev/null\n+++ b/docs/new.md\n@@ -0,0 +1 @@\n+hello\n")).toMatchObject({ ok: true, value: { file: "docs/new.md", created: true } });
  });

  test("refuses two files, no change, no headers and paths outside the repo", () => {
    expect(parsePatch(patch("a.md", "@@ -1 +1 @@", "-x", "+y") + patch("b.md", "@@ -1 +1 @@", "-x", "+y"))).toEqual({ ok: false, error: "the diff covers more than one file" });
    expect(parsePatch(patch("a.md", "@@ -1 +1 @@", " x"))).toEqual({ ok: false, error: "the diff changes nothing" });
    expect(parsePatch("@@ -1 +1 @@\n-x\n+y\n")).toMatchObject({ ok: false, error: expect.stringContaining("names no file") });
    expect(parsePatch(patch("../a.md", "@@ -1 +1 @@", "-x", "+y"))).toMatchObject({ ok: false, error: expect.stringContaining("inside the repo") });
    expect(parsePatch(patch("/etc/a.md", "@@ -1 +1 @@", "-x", "+y"))).toMatchObject({ ok: false, error: expect.stringContaining("inside the repo") });
  });

  test("a removed line that begins with dashes is not a second file", () => {
    expect(parsePatch(patch("a.sql", "@@ -1,2 +1,2 @@", "--- old comment", "+-- new comment", " x")).ok).toBe(true);
  });
});

test("reversed swaps the sides of every change", () => {
  expect(reversed("@@ -1,2 +3,4 @@ f\n-a\n+b\n c")).toBe("@@ -3,4 +1,2 @@ f\n+a\n-b\n c");
});

describe("extended headers", () => {
  const withHeader = (header: string) => `diff --git a/src/x.ts b/CLAUDE.md\n${header}\n${patch("CLAUDE.md", "@@ -1 +1 @@", "-a", "+b")}`;

  test("a rename, a symlink or a mode change is refused", () => {
    expect(parsePatch(withHeader("rename from src/x.ts\nrename to CLAUDE.md")).ok).toBe(false);
    expect(parsePatch(withHeader("new file mode 120000")).ok).toBe(false);
    expect(parsePatch(withHeader("old mode 100644\nnew mode 100755")).ok).toBe(false);
  });

  test("a plain index line and a regular new file are kept", () => {
    expect(parsePatch(withHeader("index 1111111..2222222 100644")).ok).toBe(true);
    expect(parsePatch(withHeader("new file mode 100644")).ok).toBe(true);
  });
});
