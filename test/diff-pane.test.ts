import { describe, expect, test } from "bun:test";
import { rendererFor } from "../src/diff-pane";

describe("diff pane renderer", () => {
  test("the branch scope reads in less, the turn scope in the live viewer", () => {
    expect(rendererFor({ scope: "branch", mode: "focused", relaxed: false })).toBe("less");
    expect(rendererFor({ scope: "turn", mode: "full", relaxed: true })).toBe("viewer");
  });
});
