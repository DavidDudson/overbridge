import { describe, expect, test } from "bun:test";
import { visibleCalls } from "../mods/compact-work/hooks/summary";

const quiet = (c: string) => c === "poll";

describe("visibleCalls", () => {
  test("a current call after a past one still draws", () => {
    expect(visibleCalls(["poll", "bash"], [true, false], quiet)).toEqual(["bash"]);
    expect(visibleCalls(["read", "bash"], [true, false], quiet)).toEqual(["bash"]);
  });

  test("a past call after a current one is dropped", () => {
    expect(visibleCalls(["bash", "read"], [false, true], quiet)).toEqual(["bash"]);
  });

  test("an all-past group draws nothing", () => {
    expect(visibleCalls(["bash", "read"], [true, true], quiet)).toEqual([]);
  });

  test("quiet calls are dropped in the current turn", () => {
    expect(visibleCalls(["poll", "bash"], [false, false], quiet)).toEqual(["bash"]);
  });
});
