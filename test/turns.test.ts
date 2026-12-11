import { describe, expect, test } from "bun:test";
import type { CheckRecord, ClaudeRecord } from "../src/history";
import type { RingTurn, TurnFile } from "../src/turn-snapshot";
import { dominantRepo, entriesOf, FILES_SHOWN, renderTurns, rowsOf, selectedIndex, stepTurns, targetOf, topFor, type TurnsState, wantedRows } from "../src/turns";
import { folderFor, landingFor, launchesFor } from "../src/turn-editor";

// eslint-disable-next-line no-control-regex -- stripping colour codes is the point
const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const file = (repo: string, path: string, added = 1, deleted = 0): TurnFile => ({ repo, path, added, deleted });
const tool = (at: number, name: string): ClaudeRecord => ({ kind: "claude", at, event: "PreToolUse", tool: name });
const check = (at: number, exit: number): CheckRecord => ({ kind: "check", at, repo: "a", command: "bun test", cls: "test", queuedMs: 0, runMs: 10, exit });

const ring: RingTurn[] = [
  { at: 1_000, start: { a: "x" }, end: { a: "y" }, endedAt: 2_000, prompt: "first", files: [file("a", "one.ts", 3, 1), file("b", "two.ts", 1, 0)] },
  { at: 3_000, start: { a: "y" }, prompt: "second" },
];

const records = [tool(1_100, "Bash"), tool(1_200, "Edit"), tool(1_300, "Bash"), check(1_500, 0), check(1_600, 1), tool(3_100, "Read")];

describe("dominantRepo", () => {
  test("the repo holding over half the change, else none", () => {
    expect(dominantRepo([file("a", "x", 10), file("b", "y", 1)])).toBe("a");
    expect(dominantRepo([file("a", "x", 5), file("b", "y", 5)])).toBeUndefined();
    expect(dominantRepo([])).toBeUndefined();
  });
});

describe("entriesOf", () => {
  const entries = entriesOf(ring, records, 4_000);

  test("newest first, the unfinished turn running to now", () => {
    expect(entries.map((e) => [e.prompt, e.running, e.durationMs])).toEqual([["second", true, 1_000], ["first", false, 1_000]]);
  });

  test("a turn counts the calls and checks inside its window, failed checks apart", () => {
    expect(entries[1]).toMatchObject({ calls: 3, tools: [["Bash", 2], ["Edit", 1]], checks: 2, failedChecks: 1 });
    expect(entries[0]).toMatchObject({ calls: 1, checks: 0 });
  });

  test("diff size and repos come from the files the hook recorded", () => {
    expect(entries[1]).toMatchObject({ added: 4, deleted: 1, repos: ["a", "b"], repo: "a" });
  });
});

describe("the tree", () => {
  const entries = entriesOf(ring, records, 4_000);
  const start: TurnsState = { sel: { at: 3_000 }, expanded: new Set() };

  test("collapsed turns are one row each; an expanded one adds details and its files", () => {
    expect(rowsOf(entries, new Set()).map((r) => r.kind)).toEqual(["turn", "turn"]);

    const open = rowsOf(entries, new Set([1_000]));

    expect(open.map((r) => r.kind)).toEqual(["turn", "turn", "detail", "detail", "detail", "detail", "detail", "file", "file"]);
  });

  test("a turn with more files than fit says how many more", () => {
    const many = entriesOf([{ at: 1, start: {}, end: {}, files: Array.from({ length: FILES_SHOWN + 3 }, (_, i) => file("a", `f${i}`)) }], [], 10);
    const rows = rowsOf(many, new Set([1]));

    expect(rows.filter((r) => r.kind === "file")).toHaveLength(FILES_SHOWN);
    expect(rows.at(-1)).toMatchObject({ kind: "detail", text: "… 3 more files" });
  });

  test("space expands the selected turn and again collapses it", () => {
    const opened = stepTurns(start, rowsOf(entries, start.expanded), "toggle");

    expect([...opened.expanded]).toEqual([3_000]);
    expect([...stepTurns(opened, rowsOf(entries, opened.expanded), "toggle").expanded]).toEqual([]);
  });

  test("the cursor skips detail rows and stops at the ends", () => {
    const state: TurnsState = { sel: { at: 1_000 }, expanded: new Set([1_000]) };
    const rows = rowsOf(entries, state.expanded);
    const down = stepTurns(state, rows, "down");

    expect(down.sel).toEqual({ at: 1_000, file: "a/one.ts" });
    expect(stepTurns({ ...start, expanded: new Set() }, rowsOf(entries, new Set()), "up").sel).toEqual({ at: 3_000 });
    expect(stepTurns(start, rows, "bottom").sel).toEqual({ at: 1_000, file: "b/two.ts" });
  });

  test("collapsing from a file row lands on its turn", () => {
    const state: TurnsState = { sel: { at: 1_000, file: "a/one.ts" }, expanded: new Set([1_000]) };

    expect(stepTurns(state, rowsOf(entries, state.expanded), "collapse").sel).toEqual({ at: 1_000 });
  });

  test("a selection naming a turn that left the ring falls back to the first row", () => {
    expect(selectedIndex(rowsOf(entries, new Set()), { at: 99 })).toBe(0);
  });

  test("the diff target is the turn, the newest following the live one, and the file when one is selected", () => {
    const rows = rowsOf(entries, new Set([1_000]));

    expect(targetOf(rows, { at: 3_000 }, entries)).toEqual({ at: undefined });
    expect(targetOf(rows, { at: 1_000 }, entries)).toEqual({ at: 1_000 });
    expect(targetOf(rows, { at: 1_000, file: "b/two.ts" }, entries)).toMatchObject({ at: 1_000, file: { path: "two.ts" } });
  });

  test("the window scrolls to keep the cursor in view", () => {
    expect(topFor(0, 0, 5, 20)).toBe(0);
    expect(topFor(7, 0, 5, 20)).toBe(3);
    expect(topFor(1, 3, 5, 20)).toBe(1);
    expect(topFor(19, 0, 5, 20)).toBe(15);
  });

  test("it draws a header, a row per turn at the width, and the footer", () => {
    const lines = renderTurns(rowsOf(entries, new Set()), start, 80, 6, 0).map(strip);

    expect(lines).toHaveLength(6);
    expect(lines[0]).toContain("turn");
    expect(lines[1]).toContain("● second");
    expect(lines[2]).toContain("first");
    expect(lines[2]).toContain("+4 −1");
    expect(lines.every((l) => l.length <= 80)).toBe(true);
  });
});

describe("opening a turn in the editor", () => {
  const entries = entriesOf(
    [{ at: 1, start: {}, end: {}, files: [file("a", "big.ts", 20), file("a", "gone.ts", 9), file("b", "small.ts", 1)] }],
    [],
    10,
  );

  const turn = entries[0]!;

  test("the folder is the repo the turn mostly touched, else the folder of every repo", () => {
    expect(folderFor(turn, "/ws")).toEqual({ dir: "/ws/a", repo: "a" });
    expect(folderFor({ ...turn, files: [file("a", "x", 5), file("b", "y", 5)] }, "/ws")).toEqual({ dir: "/ws" });
  });

  test("it lands on the picked file, else the biggest edit still on disk in that repo", () => {
    const exists = (f: TurnFile) => f.path !== "big.ts";

    expect(landingFor(turn, "a", undefined, () => true)?.path).toBe("big.ts");
    expect(landingFor(turn, "a", undefined, exists)?.path).toBe("gone.ts");
    expect(landingFor(turn, "a", file("b", "small.ts"), exists)?.path).toBe("small.ts");
    expect(landingFor(turn, undefined, undefined, (f) => f.repo === "b")?.path).toBe("small.ts");
  });

  test("each editor opens the folder on the file, then its diff view against the turn's start", () => {
    const vscode = launchesFor({ kind: "vscode", cmd: ["code"] }, "/ws/a", "/ws/a/big.ts", "/tmp/old.ts").map((l) => l.cmd);

    expect(vscode).toEqual([["code", "/ws/a", "--goto", "/ws/a/big.ts"], ["code", "--reuse-window", "--diff", "/tmp/old.ts", "/ws/a/big.ts"]]);
    expect(launchesFor({ kind: "zed", cmd: ["zed"] }, "/ws/a", "/ws/a/big.ts", "/tmp/old.ts").map((l) => l.cmd)[1]).toEqual(["zed", "--diff", "/tmp/old.ts", "/ws/a/big.ts"]);
    expect(launchesFor({ kind: "webstorm", cmd: ["webstorm"] }, "/ws/a", "/ws/a/big.ts", "/tmp/old.ts").map((l) => l.cmd)[1]).toEqual(["webstorm", "diff", "/tmp/old.ts", "/ws/a/big.ts"]);
  });

  test("a file the turn created has no start copy, so only the folder and file open; an unknown editor gets both as arguments", () => {
    expect(launchesFor({ kind: "vscode", cmd: ["code"] }, "/ws/a", "/ws/a/new.ts", undefined)).toHaveLength(1);
    expect(launchesFor({ kind: "other", cmd: ["nvim", "-p"] }, "/ws", undefined, undefined).map((l) => l.cmd)).toEqual([["nvim", "-p", "/ws"]]);
  });
});

describe("wantedRows", () => {
  test("fits the list: a header, its rows and the footer, at least three rows and capped at 12 (the list scrolls)", () => {
    expect(wantedRows(0)).toBe(3);
    expect(wantedRows(1)).toBe(3);
    expect(wantedRows(5)).toBe(7);
    expect(wantedRows(10)).toBe(12);
    expect(wantedRows(11)).toBe(12);
    expect(wantedRows(40)).toBe(12);
  });
});
