import { describe, expect, test } from "bun:test";
import { CaptureBuffer, DEFAULT_TAIL, hasView, parseGrep, renderOutput } from "../src/check-output";

const lines = (n: number) => Array.from({ length: n }, (_, i) => `line ${i + 1}`).join("\n");

describe("renderOutput", () => {
  test("a passing quiet run prints nothing, whatever it said", () => {
    expect(renderOutput(lines(100), 0, { quiet: true })).toBe("");
  });

  test("a failing quiet run keeps the last DEFAULT_TAIL lines and says what it dropped", () => {
    const out = renderOutput(lines(100), 1, { quiet: true }).split("\n");

    expect(out).toHaveLength(DEFAULT_TAIL + 1);
    expect(out[0]).toContain(`${100 - DEFAULT_TAIL} earlier lines`);
    expect(out.at(-1)).toBe("line 100");
  });

  test("tail alone cuts a passing run too", () => {
    expect(renderOutput(lines(10), 0, { tail: 2 })).toBe("... 8 earlier lines not shown (--tail 2)\nline 9\nline 10");
  });

  test("grep keeps matching lines, then tail cuts them", () => {
    const { regex: grep, error } = parseGrep("error|FAIL");

    expect(error).toBeUndefined();

    expect(renderOutput("ok\nerror a\nok\nFAIL b\nerror c", 1, { grep })).toBe("error a\nFAIL b\nerror c");
    expect(renderOutput("error a\nFAIL b\nerror c", 1, { grep, tail: 1 })).toBe("... 2 earlier lines not shown (--tail 1)\nerror c");
  });

  test("no view prints everything", () => {
    expect(renderOutput("a\nb\n", 1, {})).toBe("a\nb");
  });
});

describe("parseGrep and hasView", () => {
  test("a bad pattern is an error message", () => {
    expect(parseGrep("(").error).toContain("--grep expects a regular expression");
  });

  test("hasView is false for an empty view", () => {
    expect(hasView({})).toBe(false);
    expect(hasView({ quiet: false })).toBe(false);
    expect(hasView({ tail: 5 })).toBe(true);
  });
});

describe("CaptureBuffer", () => {
  test("keeps the whole output, is silent, and still gives the failure tail", () => {
    const b = new CaptureBuffer();

    b.push("a\nb\n");
    b.push("c\n");
    expect(b.silent).toBe(true);
    expect(b.output()).toBe("a\nb\nc\n");
    expect(b.tail()).toBe("a\nb\nc");
  });
});
