import { describe, expect, test } from "bun:test";
import { shadowArgv, shadowWanted } from "../src/guard-shadow";

describe("shadowWanted", () => {
  test.each([
    ["shadow, a path tool", "shadow", {}, "Read", true, true],
    ["off is the rollback", "off", {}, "Read", true, false],
    ["on is Rust's to answer, not compared", "on", {}, "Read", true, false],
    ["the kill switch wins", "shadow", { OVERBRIDGE_NO_RUST: "1" }, "Read", true, false],
    ["a zero kill switch is off", "shadow", { OVERBRIDGE_NO_RUST: "0" }, "Write", true, true],
    ["Bash is compared too", "shadow", {}, "Bash", true, true],
    ["a tool the Rust guard does not judge", "shadow", {}, "WebFetch", true, false],
    ["agy is not compared", "shadow", {}, "Read", false, false],
    ["no tool name", "shadow", {}, undefined, true, false],
  ] as const)("%s", (_name, mode, env, tool, claude, want) => {
    expect(shadowWanted(mode, env, tool, claude)).toBe(want);
  });
});

describe("shadowArgv", () => {
  test("an allow carries no reason, a block carries its text", () => {
    expect(shadowArgv("ob", undefined, "v1")).toEqual(["ob", "guard-shadow", "--version", "v1", "--ts", "allow"]);
    expect(shadowArgv("/x/ob", "no", "v1")).toEqual(["/x/ob", "guard-shadow", "--version", "v1", "--ts", "block", "--reason", "no"]);
  });
});
