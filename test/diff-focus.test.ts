import { describe, expect, test } from "bun:test";
import { focusWith, parseFocus, RECENT_MAX } from "../src/diff-focus";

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

});
