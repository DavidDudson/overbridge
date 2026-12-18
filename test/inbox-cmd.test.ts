import { describe, expect, test } from "bun:test";
import { inboxCommand } from "../src/inbox-cmd";

const wsOf = (name: string | undefined) => name ?? "ws1";

describe("inbox command", () => {
  test("an unknown subcommand or flag fails with the usage", () => {
    expect(inboxCommand(["frob"], wsOf).error).toContain("usage: overbridge inbox read");
    expect(inboxCommand(["read", "--nope"], wsOf).error).toContain("usage: overbridge inbox read");
  });

  test("a push needs a known category and a summary", () => {
    expect(inboxCommand(["push", "--category", "bogus", "--summary", "x"], wsOf).error).toContain("usage");
    expect(inboxCommand(["push", "--category", "conflict"], wsOf).error).toContain("usage");
  });
});
