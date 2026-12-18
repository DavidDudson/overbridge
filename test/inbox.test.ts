import { describe, expect, test } from "bun:test";
import { appendEvent, EMPTY_INBOX, eventOf, InboxCategory, markRead, unread, withoutOldRead, READ_KEPT_MS } from "../src/inbox";

const ev = (id: string, category: InboxCategory, atMs: number) => eventOf({ id, category, atMs, summary: id });

describe("inbox", () => {
  test("unread lists a conflict, then red CI, before a check result and the next stack, oldest first within a category", () => {
    const file = [ev("stack", InboxCategory.NextStack, 1), ev("check-old", InboxCategory.CheckResult, 2), ev("ci", InboxCategory.CiFailure, 5), ev("conflict", InboxCategory.Conflict, 9), ev("check-new", InboxCategory.CheckResult, 3)].reduce(appendEvent, EMPTY_INBOX);

    expect(unread(file).map((e) => e.id)).toEqual(["conflict", "ci", "check-old", "check-new", "stack"]);
  });

  test("an id already present is not added twice", () => {
    const once = appendEvent(EMPTY_INBOX, ev("a", InboxCategory.Info, 1));

    expect(appendEvent(once, ev("a", InboxCategory.Info, 2)).events).toHaveLength(1);
  });

  test("read events leave unread and are pruned after a day", () => {
    const file = markRead(appendEvent(EMPTY_INBOX, ev("a", InboxCategory.Info, 1)), ["a"], 10);

    expect(unread(file)).toEqual([]);
    expect(withoutOldRead(file, 10 + READ_KEPT_MS - 1).events).toHaveLength(1);
    expect(withoutOldRead(file, 10 + READ_KEPT_MS).events).toEqual([]);
  });
});
