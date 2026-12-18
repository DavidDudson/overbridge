import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { clearSeen, zeroCommentsAdvice, zeroCommentsMarker } from "../src/zero-comments-nudge";

let tmp: string;
let meta: string;
const saved = { root: process.env.OVERBRIDGE_ROOT, name: process.env.OVERBRIDGE_NAME };

const edit = (path: string, ...added: string[]) => ({
  filePath: path,
  structuredPatch: [{ oldStart: 1, oldLines: 1, newStart: 1, newLines: 1 + added.length, lines: [" keep", ...added.map((l) => "+" + l)] }],
});

const advise = (id: string, path: string, ...added: string[]) => zeroCommentsAdvice(meta, "w", { tool: "Edit", id, input: { file_path: path }, response: edit(path, ...added) });

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-zc-"));
  meta = join(tmp, ".overbridge");
  mkdirSync(join(meta, "agent"), { recursive: true });
  process.env.OVERBRIDGE_ROOT = tmp;
  process.env.OVERBRIDGE_NAME = "w";
});

afterEach(() => {
  saved.root === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved.root);
  saved.name === undefined ? delete process.env.OVERBRIDGE_NAME : (process.env.OVERBRIDGE_NAME = saved.name);
  rmSync(tmp, { recursive: true, force: true });
});

const on = () => writeFileSync(zeroCommentsMarker(meta, "w"), "");

describe("zeroCommentsAdvice", () => {
  test("mode off: no advice", () => {
    expect(advise("1", join(tmp, "w", "a.ts"), "// x")).toBeUndefined();
  });

  test("mode on: the advice names the file, the count and the first line", () => {
    on();
    const f = join(tmp, "w", "a.ts");

    expect(advise("1", f, "// x")).toBe(`Zero-comments mode: this edit to ${f} has 1 added comment line (from line 2). Remove the comments unless the code they describe is deleted; the end-of-work step offers comments worth keeping. Licence headers and generated files are exempt.`);
    expect(advise("2", join(tmp, "w", "b.ts"), "// x", "// y")).toContain("2 added comment lines (from line 2)");
    expect(advise("3", join(tmp, "w", "README.md"), "<!-- x -->")).toContain("has a README or docs change. Remove it");
  });

  test("mode on: a README change gets advice, plain code does not", () => {
    on();
    expect(advise("1", join(tmp, "w", "README.md"), "text")).toContain("README or docs");
    expect(advise("2", join(tmp, "w", "b.ts"), "const x = 1;")).toBeUndefined();
  });

  test("once per file per turn, again after a new prompt", () => {
    on();
    const f = join(tmp, "w", "a.ts");

    expect(advise("1", f, "// x")).toBeDefined();
    expect(advise("2", f, "// y")).toBeUndefined();
    expect(advise("3", join(tmp, "w", "c.ts"), "// y")).toBeDefined();
    clearSeen(meta, "w");
    expect(advise("4", f, "// z")).toBeDefined();
  });

  test("a call that is not an edit gets none", () => {
    on();
    expect(zeroCommentsAdvice(meta, "w", { tool: "Bash", id: "1", input: {}, response: {} })).toBeUndefined();
  });
});
