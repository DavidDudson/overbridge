import { describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { digitsOf, publishDigits, readDigits } from "../src/digits";

const list = [
  { tab: "@root", section: "orchestration" },
  { tab: "b", section: "workspaces" },
  { tab: "a", section: "watching" },
];

describe("sidebar digits", () => {
  test("numbers workspaces in list order and skips the orchestration tabs", () => {
    expect([...digitsOf(list)]).toEqual([["b", 1], ["a", 2]]);
  });
  test("published numbers read back; a missing or bad file reads as none", () => {
    const path = join(mkdtempSync(join(tmpdir(), "digits-")), "d.json");
    expect(readDigits(path)).toBeUndefined();
    publishDigits(list, path);
    expect(readDigits(path)?.get("a")).toBe(2);
    expect(readFileSync(path, "utf8")).toBe('{"b":1,"a":2}');
    publishDigits([...list].reverse(), path);
    expect(readDigits(path)?.get("a")).toBe(1);
  });
});
