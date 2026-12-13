import { describe, expect, test } from "bun:test";
import { add, decide, emptyBatch, Status } from "../src/change-proposal";
import { Kind } from "../src/change-proposal-classify";
import { difftOptions, hasOpenComments } from "../src/difft-options";

const propose = (kind: Kind) => ({ dir: "/r", file: "f.ts", kind, why: "w", diff: "", applied: false });

describe("hasOpenComments", () => {
  test("only a pending or changed comment proposal counts", () => {
    const pending = add(emptyBatch(), [propose(Kind.Comments)]).batch;

    expect(hasOpenComments(pending)).toBe(true);
    expect(hasOpenComments(add(emptyBatch(), [propose(Kind.Rules)]).batch)).toBe(false);
    expect(hasOpenComments(emptyBatch())).toBe(false);

    const id = pending.proposals[0]!.id;
    const approved = decide(pending, id, { status: Status.Approved });

    expect(hasOpenComments(approved)).toBe(false);
  });
});

describe("difftOptions", () => {
  test("relaxed picks the relaxed context", () => {
    const settings = { generated: [], context: 1, relaxedContext: 3 };

    expect(difftOptions(settings, false, true)).toEqual({ context: 1, ignoreComments: true });
    expect(difftOptions(settings, true, false)).toEqual({ context: 3, ignoreComments: false });
  });
});
