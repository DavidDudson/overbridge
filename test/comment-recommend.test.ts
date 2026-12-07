import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { insertComments, MAX_PER_FILE, pick, problemWith, type Proposal, renderTable, rowsOf } from "../src/comment-recommend";
import { recommendCommand } from "../src/comment-recommend-cmd";

const p = (file: string, line: number, text = "why", why = "because"): Proposal => ({ file, line, text, why });

describe("rowsOf", () => {
  test("caps each file at three and numbers the rest in order", () => {
    const { rows, dropped } = rowsOf([p("a.ts", 1), p("a.ts", 2), p("b.ts", 1), p("a.ts", 3), p("a.ts", 4), p("b.ts", 2)]);

    expect(MAX_PER_FILE).toBe(3);
    expect(rows.map((r) => [r.id, r.file, r.line])).toEqual([[1, "a.ts", 1], [2, "a.ts", 2], [3, "b.ts", 1], [4, "a.ts", 3], [5, "b.ts", 2]]);
    expect(dropped).toBe(1);
  });

  test("the table has file:line, text and reason", () => {
    const table = renderTable(rowsOf([p("a.ts", 7, "keeps the order | stable", "a reader cannot see it")]).rows);

    expect(table).toContain("| 1 | a.ts:7 | keeps the order \\| stable | a reader cannot see it |");
  });
});

describe("pick", () => {
  const { rows } = rowsOf([p("a.ts", 1), p("a.ts", 2), p("a.ts", 3)]);

  test("returns exactly the chosen rows", () => {
    expect(pick(rows, [3, 1]).map((r) => r.id)).toEqual([1, 3]);
    expect(pick(rows, [])).toEqual([]);
  });

  test("an id outside the table throws", () => {
    expect(() => pick(rows, [1, 9])).toThrow("no such comment: 9");
  });
});

describe("insertComments", () => {
  const src = "const a = 1;\nfunction f() {\n  return a;\n}\n";

  test("inserts above the line, indented like it, and changes nothing else", () => {
    const { rows } = rowsOf([p("a.ts", 3, "the one place a is read")]);

    expect(insertComments(src, "a.ts", rows)).toBe("const a = 1;\nfunction f() {\n  // the one place a is read\n  return a;\n}\n");
  });

  test("two comments above one line keep table order; several lines shift correctly", () => {
    const { rows } = rowsOf([p("a.ts", 2, "first"), p("a.ts", 2, "second"), p("a.ts", 3, "third")]);

    expect(insertComments(src, "a.ts", rows).split("\n")).toEqual(["const a = 1;", "// first", "// second", "function f() {", "  // third", "  return a;", "}", ""]);
  });

  test("uses the file's comment syntax", () => {
    expect(insertComments("x = 1\n", "a.py", rowsOf([p("a.py", 1, "n")]).rows)).toBe("# n\nx = 1\n");
    expect(insertComments("<p>x</p>\n", "a.html", rowsOf([p("a.html", 1, "n")]).rows)).toBe("<!-- n -->\n<p>x</p>\n");
    expect(insertComments("select 1;\n", "a.sql", rowsOf([p("a.sql", 1, "n")]).rows)).toBe("-- n\nselect 1;\n");
  });

  test("rows of other files are left out; a line past the end throws", () => {
    const { rows } = rowsOf([p("b.ts", 1)]);

    expect(insertComments(src, "a.ts", rows)).toBe(src);
    expect(() => insertComments(src, "b.ts", rowsOf([p("b.ts", 99)]).rows)).toThrow("the file has only 4 lines");
  });

  test("the last line is the last target, with or without a trailing newline", () => {
    expect(insertComments("a\nb\n", "a.ts", rowsOf([p("a.ts", 2, "n")]).rows)).toBe("a\n// n\nb\n");
    expect(insertComments("a\nb", "a.ts", rowsOf([p("a.ts", 2, "n")]).rows)).toBe("a\n// n\nb");
    expect(() => insertComments("a\nb\n", "a.ts", rowsOf([p("a.ts", 3)]).rows)).toThrow("only 2 lines");
    expect(() => insertComments("a\nb", "a.ts", rowsOf([p("a.ts", 3)]).rows)).toThrow("only 2 lines");
  });

  test("CRLF files keep their line endings; css gets a block comment; a shebang stays first", () => {
    expect(insertComments("a\r\nb\r\n", "a.ts", rowsOf([p("a.ts", 2, "n")]).rows)).toBe("a\r\n// n\r\nb\r\n");
    expect(insertComments("a { }\n", "a.css", rowsOf([p("a.css", 1, "n")]).rows)).toBe("/* n */\na { }\n");
    expect(() => insertComments("#!/bin/sh\necho\n", "a.sh", rowsOf([p("a.sh", 1)]).rows)).toThrow("shebang");
    expect(insertComments("#!/bin/sh\necho\n", "a.sh", rowsOf([p("a.sh", 2, "n")]).rows)).toBe("#!/bin/sh\n# n\necho\n");
  });
});

describe("problemWith", () => {
  test("flags what cannot be applied", () => {
    expect(problemWith(p("a.ts", 1))).toBeUndefined();
    expect(problemWith(p("/etc/x.ts", 1))).toContain("relative");
    expect(problemWith(p("../x.ts", 1))).toContain("relative");
    expect(problemWith(p("README.md", 1))).toContain("docs");
    expect(problemWith(p("a.xyz", 1))).toContain("no comment syntax");
    expect(problemWith(p("a.ts", 0))).toContain("line");
    expect(problemWith(p("a.ts", 1, "two\nlines"))).toContain("one non-empty line");
    expect(problemWith(p("a.html", 1, "a --> b"))).toContain("-->");
    expect(problemWith(p("a.css", 1, "a */ b"))).toContain("*/");
    expect(problemWith(p("a.vue", 1))).toContain("no comment syntax");
  });
});

describe("recommendCommand", () => {
  let dir: string;
  let out: string[];
  const log = console.log;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "overbridge-recommend-"));
    out = [];
    console.log = (s: string) => void out.push(s);
    writeFileSync(join(dir, "a.ts"), "const a = 1;\nconst b = 2;\nconst c = 3;\n");
    writeFileSync(join(dir, "proposals.json"), JSON.stringify([p("a.ts", 1, "one"), p("a.ts", 2, "two"), p("a.ts", 3, "three")]));
  });

  afterEach(() => {
    console.log = log;
    rmSync(dir, { recursive: true, force: true });
  });

  const run = (args: string[], on = true) => recommendCommand(args, { on: () => on, cwd: dir });
  const source = () => readFileSync(join(dir, "a.ts"), "utf8");

  test("mode off: exits 1, says so and changes nothing", () => {
    expect(run(["apply", "proposals.json", "--all"], false)).toBe(1);
    expect(JSON.parse(out[0]!).error).toContain("mode is off");
    expect(source()).toBe("const a = 1;\nconst b = 2;\nconst c = 3;\n");
  });

  test("table prints the rows and touches no file", () => {
    expect(run(["table", "proposals.json"])).toBe(0);
    expect(JSON.parse(out[0]!).rows).toHaveLength(3);
    expect(source()).toBe("const a = 1;\nconst b = 2;\nconst c = 3;\n");
  });

  test("apply --pick writes exactly the chosen comments", () => {
    expect(run(["apply", "proposals.json", "--pick", "1,3"])).toBe(0);
    expect(source()).toBe("// one\nconst a = 1;\nconst b = 2;\n// three\nconst c = 3;\n");
    expect(JSON.parse(out[0]!)).toEqual({ ok: true, applied: [1, 3], files: ["a.ts"] });
  });

  test("apply --all writes every row; none writes nothing", () => {
    expect(run(["apply", "proposals.json", "--pick", ""])).toBe(0);
    expect(source()).toBe("const a = 1;\nconst b = 2;\nconst c = 3;\n");
    expect(run(["apply", "proposals.json", "--all"])).toBe(0);
    expect(source().split("\n").filter((l) => l.startsWith("//"))).toHaveLength(3);
  });

  test("an unusable proposal refuses the whole run", () => {
    writeFileSync(join(dir, "proposals.json"), JSON.stringify([p("a.ts", 1), p("README.md", 1)]));
    expect(run(["apply", "proposals.json", "--all"])).toBe(1);
    expect(JSON.parse(out[0]!).problems).toHaveLength(1);
    expect(source()).toBe("const a = 1;\nconst b = 2;\nconst c = 3;\n");
  });

  test("an absolute proposals path works", () => {
    expect(run(["table", join(dir, "proposals.json")])).toBe(0);
    expect(JSON.parse(out[0]!).rows).toHaveLength(3);
  });

  test("a missing, malformed or wrongly shaped proposals file names the file and the item", () => {
    expect(() => run(["table", "nope.json"])).toThrow("nope.json: cannot read");
    writeFileSync(join(dir, "proposals.json"), "{");
    expect(() => run(["table", "proposals.json"])).toThrow("proposals.json: cannot read");
    writeFileSync(join(dir, "proposals.json"), "{}");
    expect(() => run(["table", "proposals.json"])).toThrow("expected a JSON array");
    writeFileSync(join(dir, "proposals.json"), JSON.stringify([{ file: "a.ts", line: "1", text: "x", why: "y" }]));
    expect(() => run(["table", "proposals.json"])).toThrow("item 1 needs");
  });

  test("--pick takes whole row numbers only", () => {
    expect(() => run(["apply", "proposals.json", "--pick", "abc"])).toThrow("row numbers");
    expect(() => run(["apply", "proposals.json", "--pick", "1.5"])).toThrow("row numbers");
  });

  test("a bad line in a later file leaves every file untouched; a symlink is refused", () => {
    writeFileSync(join(dir, "b.ts"), "x\n");
    writeFileSync(join(dir, "proposals.json"), JSON.stringify([p("a.ts", 1, "one"), p("b.ts", 9, "bad")]));
    expect(() => run(["apply", "proposals.json", "--all"])).toThrow("only 1 lines");
    expect(source()).toBe("const a = 1;\nconst b = 2;\nconst c = 3;\n");
    symlinkSync(join(dir, "a.ts"), join(dir, "l.ts"));
    writeFileSync(join(dir, "proposals.json"), JSON.stringify([p("l.ts", 1, "one")]));
    expect(() => run(["apply", "proposals.json", "--all"])).toThrow("symlink");
    expect(source()).toBe("const a = 1;\nconst b = 2;\nconst c = 3;\n");
  });

  test("a proposal past the cap is dropped, not validated", () => {
    writeFileSync(join(dir, "proposals.json"), JSON.stringify([p("a.ts", 1), p("a.ts", 2), p("a.ts", 3), p("README.md", 1)].concat([p("a.ts", 0)])));
    expect(run(["table", "proposals.json"])).toBe(1);
    writeFileSync(join(dir, "proposals.json"), JSON.stringify([p("a.ts", 1), p("a.ts", 2), p("a.ts", 3), p("a.ts", 0)]));
    expect(run(["table", "proposals.json"])).toBe(0);
    expect(JSON.parse(out[1]!).dropped).toBe(1);
  });

  test("apply needs --all or --pick, and an unknown row writes nothing", () => {
    expect(() => run(["apply", "proposals.json"])).toThrow("--all or --pick");
    expect(() => run(["apply", "proposals.json", "--pick", "7"])).toThrow("no such comment");
    expect(source()).toBe("const a = 1;\nconst b = 2;\nconst c = 3;\n");
  });
});
