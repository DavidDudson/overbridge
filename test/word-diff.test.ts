import { describe, expect, test } from "bun:test";
import { paintSegs, wordSegments } from "../src/word-diff";

const marked = (side: "old" | "new", before: string, after: string) => wordSegments(before, after)![side].filter((s) => s.changed).map((s) => s.text);

describe("wordSegments", () => {
  const table: [string, string, string, string[], string[]][] = [
    ["two words swapped", "The quick brown fox jumps over the lazy dog", "The quick red fox jumps over the lazy cat", ["brown", "dog"], ["red", "cat"]],
    ["a blank between two changes joins them", "call the old name now", "call the brand new name now", ["old"], ["brand new "]],
    ["an addition at the end leaves the old line unmarked", "const a = 1;", "const a = 1; // note", [], [" // note"]],
  ];

  for (const [name, before, after, old, added] of table) {
    test(name, () => {
      expect(marked("old", before, after)).toEqual(old);
      expect(marked("new", before, after)).toEqual(added);
    });
  }

  test("lines that share too little, or are too long, are shown whole", () => {
    expect(wordSegments("alpha beta gamma delta", "one two three four")).toBeUndefined();
    expect(wordSegments("old", "new")).toBeUndefined();
    expect(wordSegments("a ".repeat(400), "a ".repeat(401))).toBeUndefined();
  });

  test("the 40% sharing line and the 300-word cap are where they say", () => {
    // 4 of 10 non-blank characters shared: marked; 3 of 10: shown whole
    expect(wordSegments("abcd efghij", "abcd klmnop")).toBeDefined();
    expect(wordSegments("abc defghij", "abc klmnopq")).toBeUndefined();
    // the cap counts blanks too: 300 tokens are compared, 301 are not
    expect(wordSegments(`${"a ".repeat(149)}x `, `${"a ".repeat(149)}y `)).toBeDefined();
    expect(wordSegments(`${"a ".repeat(150)}x`, `${"a ".repeat(150)}y`)).toBeUndefined();
  });

  test("the segments rebuild each line exactly", () => {
    const pair = wordSegments("  foo(bar, baz);", "  foo(bar, qux);")!;

    expect(pair.old.map((s) => s.text).join("")).toBe("  foo(bar, baz);");
    expect(pair.new.map((s) => s.text).join("")).toBe("  foo(bar, qux);");
  });
});

describe("paintSegs", () => {
  test("changed words are bold and the rest dim, each in the line's colour", () => {
    expect(paintSegs([{ text: "a ", changed: false }, { text: "b", changed: true }], "\x1b[31m")).toBe("\x1b[31m\x1b[2ma \x1b[0m\x1b[31m\x1b[1mb\x1b[0m");
  });
});
