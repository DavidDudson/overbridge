import { describe, expect, test } from "bun:test";
import { type Batch, type ChangeProposal, isDone, nextPending, progressOf, readyToReturn, resultOf, revise, Status, unreported } from "../src/change-proposal";
import { Kind } from "../src/change-proposal-classify";

const prop = (id: number, file: string, dir: string): ChangeProposal => ({ id, dir, file, kind: Kind.Docs, why: "because", diff: "d", applied: false, status: Status.Pending, rev: 0 });

const three = (): Batch => ({ v: 1, nextId: 4, proposals: [prop(1, "a.md", "/ws/repo"), prop(2, "b.md", "/ws/repo"), prop(3, "c.md", "/ws/other")] });

const set = (b: Batch, id: number, over: Partial<ChangeProposal>): Batch => ({ ...b, proposals: b.proposals.map((p) => (p.id === id ? { ...p, ...over } : p)) });

describe("revise", () => {
  test("a changed proposal is revised back to pending with the note cleared", () => {
    const changed = set(three(), 2, { status: Status.Changed, note: "shorter", reported: false });
    const revised = revise(changed, 2, { diff: "new" });

    expect(revised.proposals[1]).toMatchObject({ status: Status.Pending, diff: "new", rev: 1 });
    expect(revised.proposals[1]).not.toHaveProperty("note");
    expect(() => revise(set(three(), 2, { status: Status.Denied }), 2, { diff: "x" })).toThrow("only a pending or changed");
    expect(() => revise(three(), 9, { diff: "x" })).toThrow("no proposal 9");
  });
});

describe("walking", () => {
  test("next pending wraps, and progress counts all", () => {
    const b = set(three(), 1, { status: Status.Denied });

    expect(nextPending(b, 0)?.id).toBe(2);
    expect(nextPending(b, 2)?.id).toBe(3);
    expect(nextPending(b, 3)?.id).toBe(2);
    expect(progressOf(b, b.proposals[1]!)).toEqual({ n: 2, m: 3 });
  });
});

describe("what a waiting review returns on", () => {
  test("nothing yet, then a note, then everything decided", () => {
    const b = three();

    expect(readyToReturn({ ...b, proposals: [] })).toBe(false);
    expect(readyToReturn(b)).toBe(false);

    const noted = set(b, 1, { status: Status.Changed, note: "no", reported: false });

    expect(readyToReturn(noted)).toBe(true);
    expect(unreported(noted).map((p) => p.id)).toEqual([1]);
    expect(readyToReturn(set(noted, 1, { reported: true }))).toBe(false);

    const all = [1, 2, 3].reduce((x, id) => set(x, id, { status: Status.Approved }), b);

    expect(isDone(all)).toBe(true);
    expect(readyToReturn(all)).toBe(true);
  });
});

describe("resultOf", () => {
  test("lists each outcome and the files to commit per repo", () => {
    let b = three();

    b = set(b, 1, { status: Status.Approved });
    b = set(b, 2, { status: Status.Denied });
    b = set(b, 3, { status: Status.Edited });

    const r = resultOf(b);

    expect(r).toMatchObject({ ok: true, done: true, total: 3, approved: [1], denied: [2], edited: [3], changed: [], pending: [] });
    expect(r.commit).toEqual([{ dir: "/ws/repo", files: ["a.md"] }, { dir: "/ws/other", files: ["c.md"] }]);
    expect(r.summary).toBe("3 proposals: 1 approved, 1 edited, 1 denied, 0 to revise, 0 pending");
  });

  test("a changed proposal keeps the batch open and carries its note", () => {
    const r = resultOf(set(three(), 2, { status: Status.Changed, note: "shorter" }));

    expect(r.done).toBe(false);
    expect(r.changed).toEqual([{ id: 2, file: "b.md", note: "shorter" }]);
    expect(r.pending).toEqual([1, 3]);
  });
});
