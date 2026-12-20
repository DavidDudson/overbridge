import { describe, expect, test } from "bun:test";
import { add, decide, emptyBatch, Status } from "../src/change-proposal";
import { Kind } from "../src/change-proposal-classify";
import { colorDiffLines, currentOf, initialUi, screen, settle, stepUi, type UiAction, type UiState, type UiStep } from "../src/change-proposal-ui";
import type { ViewerInput } from "../src/viewer-input";

const DIFF = "--- a/CLAUDE.md\n+++ b/CLAUDE.md\n@@ -1,2 +1,3 @@\n # T\n+new rule\n body\n";

const batch = () => add(emptyBatch(), [1, 2, 3].map((n) => ({ dir: "/r", file: `f${n}.md`, kind: Kind.Rules, why: `reason ${n}`, diff: DIFF, applied: false }))).batch;

const key = (k: string): ViewerInput => ({ kind: "key", key: k });

const CTX = { body: 50, height: 10 };

const NO_ACTION: UiAction = { kind: "none" };

const press = (state: UiState, ...keys: string[]): UiStep => keys.reduce<UiStep>((s, k) => stepUi(s.state, key(k), CTX), { state, action: NO_ACTION });

describe("keys", () => {
  const start = settle(initialUi(), batch());

  test("y n e are actions on the current proposal", () => {
    expect(press(start, "y").action).toEqual({ kind: "approve" });
    expect(press(start, "n").action).toEqual({ kind: "deny" });
    expect(press(start, "e").action).toEqual({ kind: "edit" });
    expect(press(start, "q").action).toEqual({ kind: "quit" });
  });

  test("c asks for text, Enter sends it, Esc cancels, an empty note is not sent", () => {
    const typing = press(start, "c", "s", "h", "o", "r", "t");

    expect(typing.state).toMatchObject({ mode: "note", input: "short" });
    expect(press(typing.state, "\x7f").state.input).toBe("shor");
    expect(press(typing.state, "enter")).toMatchObject({ action: { kind: "change", note: "short" }, state: { mode: "review", input: "" } });
    expect(press(typing.state, "escape")).toMatchObject({ action: { kind: "none" }, state: { mode: "review", input: "" } });
    expect(press(press(start, "c").state, "enter").action.kind).toBe("none");
  });

  test("y typed into a note is text, not an approval", () => {
    expect(press(start, "c", "y").action.kind).toBe("none");
    expect(press(start, "c", "y").state.input).toBe("y");
  });

  test("scrolling stays inside the diff", () => {
    expect(press(start, "j", "j").state.top).toBe(2);
    expect(press(start, "k").state.top).toBe(0);
    expect(press(start, "end").state.top).toBe(40);
    expect(stepUi(start, { kind: "wheel", lines: 3 }, CTX).state.top).toBe(3);
  });
});

describe("settle", () => {
  test("moves to the next pending proposal once the current one is decided", () => {
    const b = batch();
    const s = settle(initialUi(), b);

    expect(s.cur).toBe(1);

    const next = settle({ ...s, top: 5 }, decide(b, 1, { status: Status.Approved }));

    expect(next).toMatchObject({ cur: 2, top: 0 });
  });

  test("a changed proposal is not shown until it is revised back to pending", () => {
    let b = batch();

    for (const id of [1, 2]) b = decide(b, id, { status: Status.Denied });

    b = decide(b, 3, { status: Status.Changed, note: "x" });

    expect(settle({ ...initialUi(), cur: 3 }, b).cur).toBeUndefined();
    expect(currentOf({ ...initialUi(), cur: 3 }, b)).toBeUndefined();
  });
});

describe("screen", () => {
  const size = { rows: 12, cols: 70 };
  const plain = (rows: string[]) => rows.join("\n").replace(/\x1b\[[0-9;]*m/g, "");

  test("shows n of m, the kind, the file, the reason, the diff and the keys", () => {
    const text = plain(screen(settle(initialUi(), batch()), batch(), size));

    expect(text).toContain("propose 1 of 3");
    expect(text).toContain("rules · f1.md");
    expect(text).toContain("why: reason 1");
    expect(text).toContain("+new rule");
    expect(text).toContain("y approve  n deny  c change  e edit");
  });

  test("fills exactly the rows it is given", () => {
    expect(screen(settle(initialUi(), batch()), batch(), size)).toHaveLength(12);
  });

  test("an apply error is shown", () => {
    const b = decide(batch(), 1, { status: Status.Approved, error: "patch does not apply" });

    expect(plain(screen(settle(initialUi(), b), b, size))).toContain("could not apply: patch does not apply");
  });

  test("the note prompt replaces the keys", () => {
    expect(plain(screen({ ...settle(initialUi(), batch()), mode: "note", input: "shorter" }, batch(), size))).toContain("change> shorter");
  });

  test("when all are decided, a summary lists each outcome", () => {
    let b = batch();

    b = decide(b, 1, { status: Status.Approved });
    b = decide(b, 2, { status: Status.Denied });
    b = decide(b, 3, { status: Status.Edited });

    const text = plain(screen(settle(initialUi(), b), b, size));

    expect(text).toContain("all proposals decided");
    expect(text).toContain("1 approved, 1 edited, 1 denied");
    expect(text).toContain("2. denied");
  });

  test("while a revision is awaited it says so", () => {
    let b = batch();

    for (const id of [1, 2]) b = decide(b, id, { status: Status.Approved });

    b = decide(b, 3, { status: Status.Changed, note: "reword it" });

    expect(plain(screen(settle({ ...initialUi(), cur: 3 }, b), b, size))).toContain("waiting for the agent to revise");
  });
});

describe("terminal control text", () => {
  test("control characters from the agent are shown as dots, never drawn", () => {
    const b = add(emptyBatch(), [{ dir: "/r", file: "f\x1b[2J.md", kind: Kind.Rules, why: "why\rspoof", diff: "--- a/f.md\n+++ b/f.md\n@@ -1 +1 @@\n-a\n+harmless\r+evil\x1b[8m\n", applied: false }]).batch;
    const text = screen(settle(initialUi(), b), b, { rows: 12, cols: 80 }).join("\n");

    expect(text).not.toContain("\r");
    expect(text).not.toContain("\x1b[2J");
    expect(text).not.toContain("\x1b[8m");
    expect(text).toContain("harmless·+evil");
  });
});

describe("colorDiffLines", () => {
  const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

  test("an edited line pairs with its replacement and marks only the changed words", () => {
    const out = colorDiffLines(["@@ -1 +1 @@", "-keep the old rule here", "+keep the new rule here"]);

    expect(out[1]).toContain("\x1b[31m\x1b[1mold\x1b[0m");
    expect(out[2]).toContain("\x1b[32m\x1b[1mnew\x1b[0m");
    expect(out.map(strip)).toEqual(["@@ -1 +1 @@", "-keep the old rule here", "+keep the new rule here"]);
  });

  test("runs pair the nth removal with the nth addition, an extra addition stays whole, and a later hunk is still paired", () => {
    const out = colorDiffLines(["-one old word here", "-two old word here", "+one new word here", "+two new word here", "+extra line", " ctx", "-three old word here", "+three new word here"]);

    expect(out[0]).toContain("\x1b[31m\x1b[1mold\x1b[0m");
    expect(out[1]).toContain("\x1b[31m\x1b[1mold\x1b[0m");
    expect(out[2]).toContain("\x1b[32m\x1b[1mnew\x1b[0m");
    expect(out[3]).toContain("\x1b[32m\x1b[1mnew\x1b[0m");
    expect(out[4]).toBe("\x1b[32m+extra line\x1b[0m");
    expect(out[5]).toBe(" ctx");
    expect(out[6]).toContain("\x1b[31m\x1b[1mold\x1b[0m");
    expect(out[7]).toContain("\x1b[32m\x1b[1mnew\x1b[0m");
  });

  test("a removed line whose own text starts with -- is a removal, not a file header", () => {
    const out = colorDiffLines(["--- a/f", "+++ b/f", "@@ -1 +1 @@", "--- old comment here", "+-- new comment here"]);

    expect(out[0]).toBe("\x1b[2m--- a/f\x1b[0m");
    expect(out[3]).toContain("\x1b[31m");
    expect(out[3]).toContain("\x1b[1mold\x1b[0m");
    expect(out[4]).toContain("\x1b[1mnew\x1b[0m");
  });

  test("a line with no partner, or too unlike its partner, is coloured whole, and file headers are not lines", () => {
    expect(colorDiffLines(["-gone", "+new"])).toEqual(["\x1b[31m-gone\x1b[0m", "\x1b[32m+new\x1b[0m"]);
    expect(colorDiffLines(["--- a/f", "+++ b/f", "+added line"]).map(strip)).toEqual(["--- a/f", "+++ b/f", "+added line"]);
    expect(colorDiffLines(["-only removed"])).toEqual(["\x1b[31m-only removed\x1b[0m"]);
  });
});
