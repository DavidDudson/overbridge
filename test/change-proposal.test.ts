import { describe, expect, test } from "bun:test";
import { add, decide, emptyBatch, isDone, markReported, nextPending, progressOf, readyToReturn, resultOf, revise, Status, unreported } from "../src/change-proposal";
import { Kind } from "../src/change-proposal-classify";

const item = (file: string, dir = "/ws/repo") => ({ dir, file, kind: Kind.Docs, why: "because", diff: "d", applied: false });

const three = () => add(emptyBatch(), [item("a.md"), item("b.md"), item("c.md", "/ws/other")]).batch;

describe("add", () => {
  test("numbers from one and keeps them across calls", () => {
    const first = add(emptyBatch(), [item("a.md"), item("b.md")]);
    const more = add(first.batch, [item("c.md")]);

    expect(first.ids).toEqual([1, 2]);
    expect(more.ids).toEqual([3]);
  });

  test("a fully decided batch starts over", () => {
    const decided = decide(add(emptyBatch(), [item("a.md")]).batch, 1, { status: Status.Approved });

    expect(isDone(decided)).toBe(true);
    expect(add(decided, [item("b.md")])).toMatchObject({ ids: [1] });
  });
});

describe("decide and revise", () => {
  test("a failure leaves the proposal pending with the error, a later success clears it", () => {
    const failed = decide(three(), 1, { status: Status.Approved, error: "does not apply" });

    expect(failed.proposals[0]).toMatchObject({ status: Status.Pending, error: "does not apply" });
    expect(decide(failed, 1, { status: Status.Approved, applied: true }).proposals[0]).toMatchObject({ status: Status.Approved, applied: true });
    expect(decide(failed, 1, { status: Status.Approved, applied: true }).proposals[0]).not.toHaveProperty("error");
  });

  test("a second decision on a settled proposal changes nothing", () => {
    const denied = decide(three(), 1, { status: Status.Denied });

    expect(decide(denied, 1, { status: Status.Approved, applied: true }).proposals[0]).toMatchObject({ status: Status.Denied, applied: false });
  });

  test("a changed proposal is revised back to pending with the note cleared", () => {
    const changed = decide(three(), 2, { status: Status.Changed, note: "shorter", reported: false });
    const revised = revise(changed, 2, { diff: "new" });

    expect(revised.proposals[1]).toMatchObject({ status: Status.Pending, diff: "new", rev: 1 });
    expect(revised.proposals[1]).not.toHaveProperty("note");
    expect(() => revise(decide(three(), 2, { status: Status.Denied }), 2, { diff: "x" })).toThrow("only a pending or changed");
    expect(() => revise(three(), 9, { diff: "x" })).toThrow("no proposal 9");
  });
});

describe("walking", () => {
  test("next pending wraps, and progress counts all", () => {
    const b = decide(three(), 1, { status: Status.Denied });

    expect(nextPending(b, 0)?.id).toBe(2);
    expect(nextPending(b, 2)?.id).toBe(3);
    expect(nextPending(b, 3)?.id).toBe(2);
    expect(progressOf(b, b.proposals[1]!)).toEqual({ n: 2, m: 3 });
  });
});

describe("what a waiting review returns on", () => {
  test("nothing yet, then a note, then everything decided", () => {
    const b = three();

    expect(readyToReturn(emptyBatch())).toBe(false);
    expect(readyToReturn(b)).toBe(false);

    const noted = decide(b, 1, { status: Status.Changed, note: "no", reported: false });

    expect(readyToReturn(noted)).toBe(true);
    expect(unreported(noted).map((p) => p.id)).toEqual([1]);
    expect(readyToReturn(markReported(noted))).toBe(false);

    const all = [1, 2, 3].reduce((x, id) => decide(x, id, { status: Status.Approved }), b);

    expect(readyToReturn(all)).toBe(true);
  });
});

describe("resultOf", () => {
  test("lists each outcome and the files to commit per repo", () => {
    let b = three();

    b = decide(b, 1, { status: Status.Approved });
    b = decide(b, 2, { status: Status.Denied });
    b = decide(b, 3, { status: Status.Edited });

    const r = resultOf(b);

    expect(r).toMatchObject({ ok: true, done: true, total: 3, approved: [1], denied: [2], edited: [3], changed: [], pending: [] });
    expect(r.commit).toEqual([{ dir: "/ws/repo", files: ["a.md"] }, { dir: "/ws/other", files: ["c.md"] }]);
    expect(r.summary).toBe("3 proposals: 1 approved, 1 edited, 1 denied, 0 to revise, 0 pending");
  });

  test("a changed proposal keeps the batch open and carries its note", () => {
    const r = resultOf(decide(three(), 2, { status: Status.Changed, note: "shorter" }));

    expect(r.done).toBe(false);
    expect(r.changed).toEqual([{ id: 2, file: "b.md", note: "shorter" }]);
    expect(r.pending).toEqual([1, 3]);
  });
});

describe("add to a decided batch", () => {
  test("keeps the open review pane and the waiting call", () => {
    const item = { dir: "/r", file: "a.md", kind: Kind.Rules, why: "w", diff: "d", applied: false };
    const decided = decide({ ...add(emptyBatch(), [item]).batch, ui: 11, waiter: 12 }, 1, { status: Status.Denied });
    const next = add(decided, [item]);

    expect(next.ids).toEqual([1]);
    expect(next.batch).toMatchObject({ ui: 11, waiter: 12 });
  });
});
