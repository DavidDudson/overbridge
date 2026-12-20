import { describe, expect, test } from "bun:test";
import { type Batch, type ChangeProposal, Status } from "../src/change-proposal";
import { Kind } from "../src/change-proposal-classify";
import { colorDiffLines, screen, type UiState } from "../src/change-proposal-ui";

const DIFF = "--- a/CLAUDE.md\n+++ b/CLAUDE.md\n@@ -1,2 +1,3 @@\n # T\n+new rule\n body\n";

const prop = (id: number, over: Partial<ChangeProposal> = {}): ChangeProposal => ({ id, dir: "/r", file: `f${id}.md`, kind: Kind.Rules, why: `reason ${id}`, diff: DIFF, applied: false, status: Status.Pending, rev: 0, ...over });

/** Three proposals; `over` sets fields on the proposal with that id. */
const batch = (over: Record<number, Partial<ChangeProposal>> = {}): Batch => ({ v: 1, nextId: 4, proposals: [1, 2, 3].map((id) => prop(id, over[id])) });

const at = (cur: number | undefined, over: Partial<UiState> = {}): UiState => ({ cur, top: 0, mode: "review", input: "", ...over });

describe("screen", () => {
  const size = { rows: 12, cols: 70 };
  const plain = (rows: string[]) => rows.join("\n").replace(/\x1b\[[0-9;]*m/g, "");

  test("shows n of m, the kind, the file, the reason, the diff and the keys", () => {
    const text = plain(screen(at(1), batch(), size));

    expect(text).toContain("propose 1 of 3");
    expect(text).toContain("rules · f1.md");
    expect(text).toContain("why: reason 1");
    expect(text).toContain("+new rule");
    expect(text).toContain("y approve  n deny  c change  e edit");
  });

  test("fills exactly the rows it is given", () => {
    expect(screen(at(1), batch(), size)).toHaveLength(12);
  });

  test("an apply error is shown", () => {
    const b = batch({ 1: { error: "patch does not apply" } });

    expect(plain(screen(at(1), b, size))).toContain("could not apply: patch does not apply");
  });

  test("the note prompt replaces the keys", () => {
    expect(plain(screen(at(1, { mode: "note", input: "shorter" }), batch(), size))).toContain("change> shorter");
  });

  test("when all are decided, a summary lists each outcome", () => {
    const b = batch({ 1: { status: Status.Approved }, 2: { status: Status.Denied }, 3: { status: Status.Edited } });
    const text = plain(screen(at(undefined), b, size));

    expect(text).toContain("all proposals decided");
    expect(text).toContain("1 approved, 1 edited, 1 denied");
    expect(text).toContain("2. denied");
  });

  test("while a revision is awaited it says so", () => {
    const b = batch({ 1: { status: Status.Approved }, 2: { status: Status.Approved }, 3: { status: Status.Changed, note: "reword it" } });

    expect(plain(screen(at(3), b, size))).toContain("waiting for the agent to revise");
  });
});

describe("terminal control text", () => {
  test("control characters from the agent are shown as dots, never drawn", () => {
    const b: Batch = { v: 1, nextId: 2, proposals: [prop(1, { file: "f\x1b[2J.md", why: "why\rspoof", diff: "--- a/f.md\n+++ b/f.md\n@@ -1 +1 @@\n-a\n+harmless\r+evil\x1b[8m\n" })] };
    const text = screen(at(1), b, { rows: 12, cols: 80 }).join("\n");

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
