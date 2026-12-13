import { describe, expect, test } from "bun:test";
import { DEFAULT_VIEW } from "../src/diff-view";
import type { Selection } from "../src/diff-viewer";
import { copySequence } from "../src/term";
import { clampTop, clipAnsi, decodeViewerInput, fileAt, inlineRows, listRow, listTopFor, pairRows, paintSelection, plainCols, selectedCols, selectedText, sgrOnly, step, summaryLines, ViewerLayout, widths, type ViewerContext, type ViewerFile, type ViewerState } from "../src/diff-viewer";
import { buildDoc, visibleFiles, type LoadedFile } from "../src/diff-viewer-data";
import { analyze, focusedDiff, parseDiff, sideRows } from "../src/focused-diff";
import { validateConfig } from "../src/project-config";

// eslint-disable-next-line no-control-regex -- stripping colour codes is the point
const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const file = (label: string, added = 1, removed = 0, noise?: string): ViewerFile => ({ label, status: "modified", added, removed, noise });

const ctx = (over: Partial<ViewerContext> = {}): ViewerContext => ({ starts: [0, 10, 25], docLines: 40, summaryLines: 6, height: 10, listWidth: 20, ...over });

const at = (over: Partial<ViewerState> = {}): ViewerState => ({ sel: 0, top: 0, listTop: 0, summary: false, ...over });

describe("recent keys", () => {
  test("[ and ] ask for older and newer", () => {
    expect(step(at(), { kind: "key", key: "[" }, ctx()).action).toBe("older");
    expect(step(at(), { kind: "key", key: "]" }, ctx()).action).toBe("newer");
  });
});

describe("layout", () => {
  test("the list takes a quarter of the columns, the divider one, the diff the rest", () => {
    expect(widths(120)).toEqual({ list: 30, right: 89 });
    expect(widths(40).list).toBe(14);
  });

  test("the inline layout has no list and gives the diff every column", () => {
    expect(widths(60, ViewerLayout.Inline)).toEqual({ list: 0, right: 60 });
  });

  test("inlineRows shows context once and a run of changes as its removed lines, then its added lines", () => {
    const rows = inlineRows(
      [
        { note: "@@" },
        { left: { text: "same", removed: false }, right: { text: "same", added: false } },
        { left: { text: "a", removed: true }, right: { text: "A", added: true } },
        { left: { text: "b", removed: true }, right: { text: "B", added: true } },
        { right: { text: "C", added: true } },
        { left: { text: "end", removed: false }, right: { text: "end", added: false } },
      ],
      20,
    );

    expect(rows.map((r) => strip(r).trimEnd())).toEqual(["@@", " same", "-a", "-b", "+A", "+B", "+C", " end"]);
    expect(rows[2]).toContain("\x1b[31m");
    expect(rows[4]).toContain("\x1b[32m");
  });

  test("inlineRows fits every row to the width, signs first, tabs expanded", () => {
    const rows = inlineRows([{ left: { text: "a long removed line that does not fit", removed: true } }, { right: { text: "\tx", added: true } }], 10).map(strip);

    expect(rows).toEqual(["-a long r…", "+  x      "]);
  });

  test("focused mode drops files whose changes are all hidden; full keeps them", () => {
    const diff = [
      "diff --git a/f.ts b/f.ts", "--- a/f.ts", "+++ b/f.ts", "@@ -1,3 +1,3 @@", " keep", "-const old = 1;", "+const renamed = 2;", " tail",
      "diff --git a/bun.lock b/bun.lock", "--- a/bun.lock", "+++ b/bun.lock", "@@ -1,1 +1,1 @@", "-a", "+b", "",
    ].join("\n");

    const loaded: LoadedFile[] = analyze(parseDiff(diff), { generated: ["bun.lock"] }).map((f) => ({ file: f, target: { repo: "r", dir: "/nowhere", base: "HEAD" }, settings: { generated: [], context: 1, relaxedContext: 3 }, findings: [], ignoreComments: false, entry: file(f.path) }));

    expect(visibleFiles(loaded, DEFAULT_VIEW).map((f) => f.file.path)).toEqual(["f.ts"]);
    expect(visibleFiles(loaded, { ...DEFAULT_VIEW, mode: "full" }).map((f) => f.file.path)).toEqual(["f.ts", "bun.lock"]);
  });

  test("buildDoc lays the focused diff out inline for the pane and side by side for the overlay", () => {
    const diff = ["diff --git a/f.ts b/f.ts", "--- a/f.ts", "+++ b/f.ts", "@@ -1,3 +1,3 @@", " keep", "-const old = 1;", "+const renamed = 2;", " tail", ""].join("\n");

    const loaded = analyze(parseDiff(diff)).map((f) => ({
      file: f,
      target: { repo: "r", dir: "/nowhere", base: "HEAD" },
      settings: { generated: [], context: 1, relaxedContext: 3 },
      entry: file(f.path),
      findings: [],
      ignoreComments: false,
    }));

    const inline = buildDoc(loaded, DEFAULT_VIEW, 40, ViewerLayout.Inline).lines.map((l) => strip(l).trimEnd());
    const split = buildDoc(loaded, DEFAULT_VIEW, 40, ViewerLayout.Split).lines.map(strip);

    expect(inline).toContain("-const old = 1;");
    expect(inline).toContain("+const renamed = 2;");
    expect(inline.some((l) => l.includes("│"))).toBe(false);
    expect(split.some((l) => l.includes("const old = 1;") && l.includes("│") && l.includes("const renamed = 2;"))).toBe(true);
  });

  test("pairRows puts removed lines left in red and added lines right in green, notes across", () => {
    const rows = pairRows([{ note: "@@ -1 +1 @@" }, { left: { text: "old", removed: true }, right: { text: "new", added: true } }, { left: { text: "same", removed: false }, right: { text: "same", added: false } }], 41);
    expect(strip(rows[0]!).trimEnd()).toBe("@@ -1 +1 @@");
    expect(rows[1]).toContain("\x1b[31mold");
    expect(rows[1]).toContain("\x1b[32mnew");
    expect(strip(rows[1]!)).toBe(`${"old".padEnd(19)} │ ${"new".padEnd(19)}`);
    expect(rows[2]).not.toContain("\x1b[3");
  });

  test("an edited line shows its changed words bold, side by side and inline", () => {
    const rows = [{ left: { text: "let x = oldName + 1;", removed: true }, right: { text: "let x = newName + 1;", added: true } }];
    const split = pairRows(rows, 61)[0]!;
    const inline = inlineRows(rows, 30);

    expect(split).toContain("\x1b[31m\x1b[1moldName\x1b[0m");
    expect(split).toContain("\x1b[32m\x1b[1mnewName\x1b[0m");
    expect(split).toContain("\x1b[31m\x1b[2mlet x = \x1b[0m");
    expect(strip(split)).toBe(`${"let x = oldName + 1;".padEnd(29)} │ ${"let x = newName + 1;".padEnd(29)}`);
    expect(inline.map(strip)).toEqual(["-let x = oldName + 1;".padEnd(30), "+let x = newName + 1;".padEnd(30)]);
    expect(inline[0]).toContain("\x1b[31m\x1b[1moldName\x1b[0m");
  });

  test("a long edited line is cut with an ellipsis and keeps its width", () => {
    const row = pairRows([{ left: { text: "const value = oldName + somethingVeryLongHere;", removed: true }, right: { text: "const value = newName + somethingVeryLongHere;", added: true } }], 31)[0]!;

    expect(strip(row)).toHaveLength(31);
    expect(strip(row)).toContain("…");
  });

  test("clipAnsi cuts visible columns and keeps escape sequences whole", () => {
    expect(strip(clipAnsi("\x1b[31mabcdef\x1b[0m", 3))).toBe("abc");
    expect(clipAnsi("\x1b[31mabcdef", 3)).toBe("\x1b[31mabc\x1b[0m");
  });

  test("a changed file's own escape sequences never reach the terminal, only plain colour does", () => {
    const hostile = "\x1b[32m+\x1b]52;c;ZXZpbA==\x07ok\x1b]0;title\x1b\\\x1b[2Jmore\x08\x1b[0m";
    // an unterminated OSC must not swallow what follows it
    expect(sgrOnly(hostile)).toBe("\x1b[32m+]52;c;ZXZpbA==ok]0;title\\[2Jmore\x1b[0m");
    expect(sgrOnly("\x1b]52;c;x\nhidden line")).toBe("]52;c;x\nhidden line");
    expect(sgrOnly("a\tb\nc\rd\u009b2J\u202eevil")).toBe("a\tb\ncd2Jevil");
    // conceal, reverse and the like are not colour
    expect(sgrOnly("\x1b[8msecret\x1b[7mx\x1b[38;5;196mred\x1b[38;2;1;2;3mrgb\x1b[1;32mok")).toBe("[8msecret[7mx\x1b[38;5;196mred\x1b[38;2;1;2;3mrgb\x1b[1;32mok");
    // the clipper is the last gate for every row
    expect(clipAnsi("\x1b]52;c;x\x07\x1b[32mabc", 10)).toBe("]52;c;x\x1b[32mabc\x1b[0m");
    expect(clipAnsi("a\rb\u009dc\x1b[8md", 10)).toBe("abc[8md\x1b[0m");
  });

  test("a list row ends in its counts and cuts a long path from the left", () => {
    const row = strip(listRow(file("packages/app/src/some/deep/file.ts", 12, 3), false, 30));
    expect(row).toHaveLength(30);
    expect(row.trimEnd().endsWith("+12 −3")).toBe(true);
    expect(row).toContain("…");
    expect(row).toContain("file.ts");
  });

  test("the list window moves only as far as the chosen file needs", () => {
    expect(listTopFor(3, 0, 5, 20)).toBe(0);
    expect(listTopFor(7, 0, 5, 20)).toBe(3);
    expect(listTopFor(1, 3, 5, 20)).toBe(1);
    expect(listTopFor(19, 0, 5, 20)).toBe(15);
  });

  test("fileAt finds the file holding a line and clampTop keeps the window inside", () => {
    expect(fileAt([0, 10, 25], 9)).toBe(0);
    expect(fileAt([0, 10, 25], 10)).toBe(1);
    expect(fileAt([0, 10, 25], 99)).toBe(2);
    expect(clampTop(99, 40, 10)).toBe(30);
    expect(clampTop(-5, 40, 10)).toBe(0);
  });
});

describe("keys", () => {
  test("decodes keys, the wheel and a left click", () => {
    expect(decodeViewerInput("j\x1b[B\x1b[6~")).toEqual([
      { kind: "key", key: "j" },
      { kind: "key", key: "down" },
      { kind: "key", key: "pgdn" },
    ]);

    expect(decodeViewerInput("\x1b[<64;5;5M\x1b[<65;5;5M")).toEqual([
      { kind: "wheel", lines: -3 },
      { kind: "wheel", lines: 3 },
    ]);

    expect(decodeViewerInput("\x1b[<0;4;7M\x1b[<0;4;7m")).toEqual([
      { kind: "click", col: 3, row: 6 },
      { kind: "release", col: 3, row: 6 },
    ]);
    expect(decodeViewerInput("\x1b[<32;9;8M")).toEqual([{ kind: "drag", col: 8, row: 7 }]);
    expect(decodeViewerInput("\x1b[<2;4;7M")).toEqual([]);
    expect(decodeViewerInput("\x1b")).toEqual([{ kind: "key", key: "escape" }]);
  });

  test("arrows choose a file and the diff jumps to where it starts", () => {
    expect(step(at(), { kind: "key", key: "down" }, ctx()).state).toMatchObject({ sel: 1, top: 10 });
    expect(step(at({ sel: 2, top: 25 }), { kind: "key", key: "up" }, ctx()).state).toMatchObject({ sel: 1, top: 10 });
    // past the ends stays put
    expect(step(at(), { kind: "key", key: "up" }, ctx()).state).toMatchObject({ sel: 0, top: 0 });
  });

  test("the last file jumps no further than the window can scroll", () => {
    expect(step(at({ sel: 1 }), { kind: "key", key: "down" }, ctx()).state).toMatchObject({ sel: 2, top: 25 });
    expect(step(at({ sel: 1 }), { kind: "key", key: "down" }, ctx({ docLines: 30 })).state).toMatchObject({ sel: 2, top: 20 });
  });

  test("scrolling the whole diff moves the chosen file to the one in view", () => {
    const afterWheel = step(at(), { kind: "wheel", lines: 12 }, ctx()).state;
    expect(afterWheel).toMatchObject({ top: 12, sel: 1 });
    expect(step(afterWheel, { kind: "key", key: "G" }, ctx()).state).toMatchObject({ top: 30, sel: 2 });
    expect(step(afterWheel, { kind: "key", key: "g" }, ctx()).state).toMatchObject({ top: 0, sel: 0 });
    expect(step(at(), { kind: "key", key: " " }, ctx()).state.top).toBe(9);
    expect(step(at({ top: 9 }), { kind: "key", key: "b" }, ctx()).state.top).toBe(0);
  });

  test("clicking a list row jumps to that file; clicking the diff does nothing", () => {
    expect(step(at(), { kind: "click", col: 3, row: 3 }, ctx()).state).toMatchObject({ sel: 2, top: 25 });
    expect(step(at(), { kind: "click", col: 30, row: 3 }, ctx()).state).toEqual(at());
    expect(step(at(), { kind: "click", col: 3, row: 0 }, ctx()).state).toEqual(at());
    expect(step(at(), { kind: "click", col: 3, row: 9 }, ctx()).state).toEqual(at());
  });

  test("v, t, c, r and q ask the loop; s toggles the summary, and choosing a file leaves it", () => {
    for (const [key, action] of [["v", "mode"], ["t", "scope"], ["c", "context"], ["r", "refresh"], ["q", "quit"], ["escape", "quit"]] as const) expect(step(at(), { kind: "key", key }, ctx()).action).toBe(action);

    const summary = step(at({ sel: 1, top: 10 }), { kind: "key", key: "s" }, ctx()).state;
    expect(summary).toMatchObject({ summary: true, top: 0 });
    expect(step(summary, { kind: "key", key: "s" }, ctx()).state).toMatchObject({ summary: false, top: 10 });
    expect(step(summary, { kind: "key", key: "down" }, ctx()).state).toMatchObject({ summary: false, sel: 2, top: 25 });
    // the summary scrolls on its own length
    expect(step(summary, { kind: "wheel", lines: 99 }, ctx({ summaryLines: 14 })).state.top).toBe(4);
  });
});

describe("summary view", () => {
  test("totals in the header, one row per file, and why focused hides a file", () => {
    const lines = summaryLines([file("src/a.ts", 3, 1), file("bun.lock", 40, 40, "generated")], DEFAULT_VIEW, ["files  2 → 1  (-50%)"]).map(strip);
    expect(lines[0]).toContain("2 files +43 −41");
    expect(lines.some((l) => l.includes("src/a.ts") && l.includes("+3 −1"))).toBe(true);
    expect(lines.some((l) => l.includes("bun.lock") && l.includes("hidden when focused: generated"))).toBe(true);
    expect(lines.at(-1)).toContain("files  2 → 1");
  });

  test("no files says so", () => {
    expect(summaryLines([], DEFAULT_VIEW, []).map(strip).join("\n")).toContain("no changes");
  });
});

/** A hunk with `before` context lines, one change, and `after` context lines. */
function bigHunk(before: number, after: number): string {
  const ctxLines = (n: number, tag: string) => Array.from({ length: n }, (_, i) => ` ${tag}${i}`);
  const body = [...ctxLines(before, "before"), "-const a = 1;", "+const a = 2;", ...ctxLines(after, "after")];

  return ["diff --git a/src/a.ts b/src/a.ts", "index 111..222 100644", "--- a/src/a.ts", "+++ b/src/a.ts", `@@ -1,${before + 1 + after} +1,${before + 1 + after} @@`, ...body, ""].join("\n");
}

describe("context lines", () => {
  test("the focused diff keeps only `context` lines either side, and more when relaxed", () => {
    const text = bigHunk(3, 3);
    const tight = strip(focusedDiff(text, { context: 1 }));
    expect(tight).toContain(" before2");
    expect(tight).not.toContain("before1");
    expect(tight).toContain(" after0");
    expect(tight).not.toContain("after1");

    const relaxed = strip(focusedDiff(text, { context: 3 }));
    expect(relaxed).toContain("before0");
    expect(relaxed).toContain("after2");
  });

  test("side rows trim context the same way", () => {
    const [f] = analyze(parseDiff(bigHunk(3, 3)));
    const text = (context: number) => sideRows(f!, undefined, context).flatMap((r) => ("note" in r ? [] : [r.left?.text ?? ""]));
    expect(text(1)).toEqual(["before2", "const a = 1;", "after0"]);
    expect(text(3)).toHaveLength(7);
  });
});

describe("diff config", () => {
  test("context defaults to 1 and relaxed to 3, and both can be set from the root config", () => {
    expect(validateConfig({}, "config.yml", { root: true }).diff).toMatchObject({ context: 1, relaxedContext: 3 });
    expect(validateConfig({ diff: { context: 2, "relaxed-context": 6 } }, "config.yml", { root: true }).diff).toMatchObject({ context: 2, relaxedContext: 6 });
    expect(() => validateConfig({ diff: { context: 0 } }, "config.yml", { root: true })).toThrow(/context/);
    expect(() => validateConfig({ diff: { context: 2 } }, "overbridge.yml")).toThrow(/only allowed in the root config/);
  });
});

describe("selection", () => {
  const sel = (a: [number, number], b: [number, number]) => ({ from: { col: a[0], row: a[1] }, to: { col: b[0], row: b[1] } });

  test.each<[string, Selection, number, [number, number] | undefined]>([
    ["one row, dragged left", sel([8, 2], [3, 2]), 2, [3, 9]],
    ["first row of a span", sel([4, 1], [2, 3]), 1, [4, Infinity]],
    ["middle row of a span", sel([4, 1], [2, 3]), 2, [0, Infinity]],
    ["last row of a span", sel([4, 1], [2, 3]), 3, [0, 3]],
    ["above the span", sel([4, 1], [2, 3]), 0, undefined],
    ["upward drag", sel([2, 3], [4, 1]), 1, [4, Infinity]],
  ])("covers %s", (_n, s, row, want) => {
    expect(selectedCols(s, row)).toEqual(want);
  });

  test("copies the covered cells of each row past the list column, keeping indentation", () => {
    const rows = ["", "  \x1b[32mfoo bar\x1b[0m", "baz   "];

    expect(selectedText(rows, sel([2, 1], [4, 2]), 2)).toBe("  foo bar\nbaz");
    expect(selectedText(rows, sel([4, 1], [4, 1]), 2)).toBe("f");
    expect(selectedText(rows, sel([4, 0], [4, 0]), 2)).toBe("");
  });

  test("the clipboard sequence is OSC 52 over the UTF-8 base64", () => {
    expect(copySequence("héllo")).toBe("\x1b]52;c;aMOpbGxv\x07");
  });

  test("a drag or release moves nothing", () => {
    const s = { sel: 1, top: 4, listTop: 0, summary: false };

    expect(step(s, { kind: "drag", col: 5, row: 3 }, ctx()).state).toEqual(s);
    expect(step(s, { kind: "release", col: 5, row: 3 }, ctx()).state).toEqual(s);
  });

  test("inverts and copies the same cells, colours aside, wide characters whole", () => {
    expect(paintSelection("\x1b[32mabcd\x1b[0m", 1, 3)).toBe("\x1b[32ma\x1b[7mb\x1b[27m\x1b[7mc\x1b[27md\x1b[0m");
    expect(plainCols("\x1b[32mabcd\x1b[0m", 1, 3)).toBe("bc");
    expect(plainCols("a🙂b  ", 1, Infinity)).toBe("🙂b");
    expect(plainCols("a🙂b", 2, 3)).toBe("");
    expect(plainCols("a✈\u{fe0f}b", 1, 2)).toBe("✈\u{fe0f}");
  });
});
