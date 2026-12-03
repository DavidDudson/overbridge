import { describe, expect, test } from "bun:test";
import { ICON } from "../src/icons";
import { ciLook, HEALTH_LOOK } from "../src/pr-look";
import { STAGE_LOOK } from "../src/pr-stage";
import { PR_LOOK } from "../src/top";

const distinct = (icons: readonly string[]) => new Set(icons).size === icons.length;

describe("icons", () => {
  test("every icon is its own glyph", () => {
    expect(distinct(Object.values(ICON))).toBe(true);
  });

  test("states a table tells apart draw different glyphs, since the glyphs have one colour", () => {
    expect(distinct(Object.values(STAGE_LOOK).map((l) => l.icon))).toBe(true);
    expect(distinct(Object.values(HEALTH_LOOK).map((l) => l.icon))).toBe(true);
    expect(distinct((["success", "failure", "pending", "none"] as const).map((c) => ciLook(c).icon))).toBe(true);
    expect(distinct(Object.values(PR_LOOK).map((l) => l.icon))).toBe(true);
  });
});
