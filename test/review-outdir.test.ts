import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { OUT_MARKER, prepareOutDir } from "../src/review-run";

const temp = () => mkdtempSync(join(tmpdir(), "review-out-"));

describe("prepareOutDir", () => {
  test("a fresh folder is created with the marker; a reused one loses its json but keeps other files", () => {
    const d = join(temp(), "mob-x");
    prepareOutDir(d);
    expect(existsSync(join(d, OUT_MARKER))).toBe(true);
    writeFileSync(join(d, "security.json"), "{}");
    writeFileSync(join(d, "diff.patch"), "x");
    prepareOutDir(d);
    expect(readdirSync(d).toSorted()).toEqual([OUT_MARKER, "diff.patch"]);
  });

  test("an empty existing folder is taken; a non-empty one without the marker is refused and untouched", () => {
    const empty = temp();
    prepareOutDir(empty);
    expect(existsSync(join(empty, OUT_MARKER))).toBe(true);
    const repo = temp();
    writeFileSync(join(repo, "package.json"), "{}");
    mkdirSync(join(repo, "src"));
    expect(() => prepareOutDir(repo)).toThrow("--out");
    expect(readdirSync(repo).toSorted()).toEqual(["package.json", "src"]);
  });
});
