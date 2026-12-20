import { describe, expect, test } from "bun:test";
import { rustHookBin } from "../src/scaffold";

describe("the Rust hook binary", () => {
  test.each([
    { name: "installed", env: { OVERBRIDGE_HOOK_BIN: "/bin/ob-hook" }, want: "/bin/ob-hook" },
    { name: "not installed means no hooks", env: { PATH: "/nonexistent" }, want: undefined },
  ])("$name", ({ env, want }) => {
    expect(rustHookBin(env)).toBe(want);
  });
});
