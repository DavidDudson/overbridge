import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { focusWith, parseFocus, readFocus, RECENT_MAX, writeFocus } from "../src/diff-focus";

describe("diff focus", () => {
  test("a new path leads recent and bumps seq", () => {
    const a = focusWith(undefined, "/a");
    const b = focusWith(a, "/b");

    expect(b).toEqual({ seq: 2, recent: ["/b", "/a"] });
  });

  test("a repeat moves to the front once, and still bumps seq", () => {
    const c = focusWith(focusWith(focusWith(undefined, "/a"), "/b"), "/a");

    expect(c).toEqual({ seq: 3, recent: ["/a", "/b"] });
  });

  test("recent is capped", () => {
    let f = focusWith(undefined, "/0");

    for (let i = 1; i < RECENT_MAX + 5; i++) f = focusWith(f, `/${i}`);

    expect(f.recent).toHaveLength(RECENT_MAX);
    expect(f.recent[0]).toBe(`/${RECENT_MAX + 4}`);
  });

  test("parse tolerates junk", () => {
    expect(parseFocus("nope")).toBeUndefined();
    expect(parseFocus('{"seq":2,"recent":["/a",3]}')).toEqual({ seq: 2, recent: ["/a"] });
  });


  test("writeFocus and readFocus round trip, and a repeat bumps seq", () => {
    const meta = mkdtempSync(join(tmpdir(), "focus-"));

    try {
      writeFocus(meta, "w1", "/a");
      writeFocus(meta, "w1", "/b");
      writeFocus(meta, "w1", "/a");

      expect(readFocus(meta, "w1")).toEqual({ seq: 3, recent: ["/a", "/b"] });
      expect(readFocus(meta, "other")).toBeUndefined();
    } finally {
      rmSync(meta, { recursive: true, force: true });
    }
  });
});
