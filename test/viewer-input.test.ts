import { describe, expect, test } from "bun:test";
import { clipAnsi, decodeViewerInput } from "../src/viewer-input";

describe("viewer input", () => {
  test("clipAnsi cuts visible columns and keeps escape sequences whole", () => {
    expect(Bun.stripANSI(clipAnsi("\x1b[31mabcdef\x1b[0m", 3))).toBe("abc");
    expect(clipAnsi("\x1b[31mabcdef", 3)).toBe("\x1b[31mabc\x1b[0m");
  });

  test("decodes keys, the wheel and a left click", () => {
    expect(decodeViewerInput("j\x1b[B\x1b[6~")).toEqual([
      { kind: "key", key: "j" },
      { kind: "key", key: "down" },
      { kind: "key", key: "pgdn" },
    ]);

    expect(decodeViewerInput("\x1b[<64;5;5M\x1b[<65;5;5M")).toEqual([
      { kind: "wheel", lines: -3 },
      { kind: "wheel", lines: 3 },
    ]);

    expect(decodeViewerInput("\x1b[<0;4;7M\x1b[<0;4;7m")).toEqual([
      { kind: "click", col: 3, row: 6 },
      { kind: "release", col: 3, row: 6 },
    ]);
    expect(decodeViewerInput("\x1b[<32;9;8M")).toEqual([{ kind: "drag", col: 8, row: 7 }]);
    expect(decodeViewerInput("\x1b[<2;4;7M")).toEqual([]);
    expect(decodeViewerInput("\x1b")).toEqual([{ kind: "key", key: "escape" }]);
  });
});
