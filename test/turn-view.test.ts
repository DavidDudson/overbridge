import { describe, expect, test } from "bun:test";
import { promptTitle, PROMPT_TITLE_CHARS, startTurn } from "../src/turn-snapshot";

describe("a turn's title", () => {
  test("the first non-empty line, squeezed and cut", () => {
    expect(promptTitle("\n  fix   the  bug \nmore")).toBe("fix the bug");
    expect(promptTitle("x".repeat(PROMPT_TITLE_CHARS + 50))).toHaveLength(PROMPT_TITLE_CHARS);
    expect(promptTitle("  \n ")).toBeUndefined();
    expect(promptTitle(undefined)).toBeUndefined();
  });

  test("a turn started with a prompt keeps it", () => {
    expect(startTurn([], 1, { r: "a".repeat(40) }, "do it")[0]).toMatchObject({ at: 1, prompt: "do it" });
    expect(startTurn([], 1, { r: "a".repeat(40) })[0]).not.toHaveProperty("prompt");
  });
});
