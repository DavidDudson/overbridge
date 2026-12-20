import { describe, expect, test } from "bun:test";
import { analyze, importTarget, Noise, parseDiff } from "../src/focused-diff";

/** A one-hunk diff for `path` from raw body lines (each starting with ` `, `-` or `+`). */
function hunkDiff(path: string, body: string[]): string {
  const old = body.filter((l) => l[0] !== "+").length;
  const now = body.filter((l) => l[0] !== "-").length;

  return [`diff --git a/${path} b/${path}`, "index 111..222 100644", `--- a/${path}`, `+++ b/${path}`, `@@ -1,${old} +1,${now} @@`, ...body, ""].join("\n");
}

const noises = (diff: string) =>
  analyze(parseDiff(diff))
    .flatMap((f) => f.hunks.flatMap((h) => h.parts))
    .flatMap((p) => (p.context ? [] : [p.noise]));

describe("parseDiff", () => {
  test("reads files, statuses, renames and hunks by line count", () => {
    const text = [
      "diff --git a/a.ts b/a.ts",
      "--- a/a.ts",
      "+++ b/a.ts",
      "@@ -1,2 +1,2 @@ fn",
      "--- not a header",
      "+++ also content",
      "diff --git a/old.ts b/new.ts",
      "similarity index 90%",
      "rename from old.ts",
      "rename to new.ts",
      "diff --git a/n.ts b/n.ts",
      "new file mode 100644",
      "--- /dev/null",
      "+++ b/n.ts",
      "@@ -0,0 +1 @@",
      "+x",
      "",
    ].join("\n");

    const [a, r, n] = parseDiff(text);
    expect(a!.hunks[0]!.lines).toMatchObject([
      { kind: "-", text: "-- not a header" },
      { kind: "+", text: "++ also content" },
    ]);
    expect(r).toMatchObject({ status: "renamed", oldPath: "old.ts", path: "new.ts", similarity: 90 });
    expect(n).toMatchObject({ status: "added", path: "n.ts" });
  });
});

const FILLER = [" k1", " k2", " k3", " k4", " k5", " k6", " k7"];
const MOVED_LINES = ["function helper1(a: number) { return a * 1; }","function helper2(a: number) { return a * 2; }","function helper3(a: number) { return a * 3; }"];

describe("noise classification", () => {
  test("formatting: whitespace, semicolons, trailing commas, quote style, reflow", () => {
    expect(noises(hunkDiff("a.ts", ["-const a = {b: 1, c: 'x'};", "+const a = {", '+  b: 1,', '+  c: "x",', "+};"]))).toEqual([Noise.Format]);
    expect(noises(hunkDiff("a.ts", ["-foo(a)", "+foo(a);"]))).toEqual([Noise.Format]);
    expect(noises(hunkDiff("a.ts", ["+", "+"]))).toEqual([Noise.Format]);
  });

  test("a real change is not formatting", () => {
    expect(noises(hunkDiff("a.ts", ["-foo(a)", "+foo(b)"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["-let x = 1", "+letx = 1"]))).toEqual([undefined]);
  });

  test("indentation is meaning in Python and YAML", () => {
    expect(noises(hunkDiff("a.py", ["-    return 1", "+        return 1"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["-    return 1", "+        return 1"]))).toEqual([Noise.Format]);
    expect(noises(hunkDiff("a.yml", ["-  a: 1", "+    a: 1"]))).toEqual([undefined]);
  });

  test("imports per language, including a member added inside multi-line braces", () => {
    expect(noises(hunkDiff("a.ts", ['-import { a } from "x";', '+import { a, b } from "x";']))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("a.ts", ["+import type { T } from './t'"]))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("a.ts", ["+const fs = require('fs');"]))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("a.py", ["+from os import path", "+import sys"]))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("a.rs", ["+use std::io;"]))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("a.go", [" import (", '+\t"fmt"', " )"]))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("A.java", ["+import java.util.List;"]))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("a.c", ["+#include <stdio.h>"]))).toEqual([Noise.Imports]);
    expect(noises(hunkDiff("a.ts", [" import {", "+  useState,", " } from 'react';"]))).toEqual([Noise.Imports]);
  });

  test("an import line mixed with code, or a lone member outside an import, is signal", () => {
    expect(noises(hunkDiff("a.ts", ['+import { a } from "x";', "+run(a);"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", [" const o = {", "+  useState,", " };"]))).toEqual([undefined]);
  });

  test("a run of lines that only moved within its file is hidden at both ends", () => {
    expect(noises(hunkDiff("a.ts", [...MOVED_LINES.map((l) => `-${l}`), ...FILLER, ...MOVED_LINES.map((l) => `+${l}`)]))).toEqual([Noise.Moved, Noise.Moved]);
  });

  test("a moved run does not hide a changed short line, an edit, a single line, or a duplicated copy", () => {
    const base = MOVED_LINES.map((l) => `-${l}`);
    const moved = MOVED_LINES.map((l) => `+${l}`);

    expect(noises(hunkDiff("a.ts", [...base, "-limit = 1", ...FILLER, ...moved]))[0]).toBeUndefined();
    expect(noises(hunkDiff("a.ts", ["-function helper(a: number) { return a * 2; }", " keep", "+function helper(a: number) { return a * 3; }"]))).toEqual([undefined, undefined]);
    expect(noises(hunkDiff("a.ts", [`-${MOVED_LINES[0]}`, ...FILLER, `+${MOVED_LINES[0]}`]))).toEqual([undefined, undefined]);
    expect(noises(hunkDiff("a.ts", [...base, ...FILLER, ...moved, ...FILLER, ...moved]))).toEqual([undefined, undefined, undefined]);
  });

  test("short generic lines are never moved", () => {
    expect(noises(hunkDiff("a.ts", ["-  return;", " x", "+  return;"]))).toEqual([undefined, undefined]);
  });
});

describe("noise classification, languages and joined lines", () => {
  test("quote style and semicolons are cosmetic only where the language says so", () => {
    expect(noises(hunkDiff("a.rs", ["-let c = 'a';", '+let c = "a";']))).toEqual([undefined]);
    expect(noises(hunkDiff("a.go", ["-r := 'a'", '+r := "a"']))).toEqual([undefined]);
    expect(noises(hunkDiff("a.sh", ["-echo '$HOME'", '+echo "$HOME"']))).toEqual([undefined]);
    expect(noises(hunkDiff("a.rs", ["-x", "+x;"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.py", ["-s = 'a'", '+s = "a"']))).toEqual([Noise.Format]);
    expect(noises(hunkDiff("a.ts", ["-s = 'a\"b'", '+s = "a"b"']))).toEqual([undefined]);
  });

  test("joining lines is signal when it comments code out or ends a statement early", () => {
    expect(noises(hunkDiff("a.ts", ["-check(user); // ok", "-deny();", "+check(user); // ok deny();"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["-return", "-value;", "+return value;"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["-a", "-(b)", "+a;", "+(b)"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["-a + +b", "+a ++ b"]))).toEqual([undefined]);
  });

  test("star lines are comments only inside a comment", () => {
    expect(noises(hunkDiff("a.ts", [" total = base", "-  * 2", "+  * 3"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", [" /**", " * a", "-* b", "+* c"]))).toEqual([Noise.Comments]);
    expect(noises(hunkDiff("a.ts", ["+/*", " code()", "+*/"]))).toEqual([undefined, undefined]);
  });

  test("code beside a comment, directives, empty statements and line endings are signal", () => {
    expect(noises(hunkDiff("a.ts", ["+/* t */ grantAdmin();"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["+*/ grantAdmin(); /*"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["+/* t */"]))).toEqual([Noise.Comments]);
    expect(noises(hunkDiff("a.sh", ["-#!/bin/sh", "+#!/bin/bash"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.go", ["-//go:build linux", "+//go:build windows"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", ["-if (!ok);", "+if (!ok)", " foo();"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.sh", ["-set -e\r", "+set -e"]))).toEqual([undefined]);
    expect(noises(hunkDiff("a.ts", [" total = base", "   * rate", "-  * fee", "+  * 0"]))).toEqual([undefined]);
  });

  test("a moved run cannot take a deleted brace with it", () => {
    const run = MOVED_LINES.map((l) => `-${l}`);
    const back = MOVED_LINES.map((l) => `+${l}`);

    expect(noises(hunkDiff("a.ts", [...run, "-}", ...FILLER, ...back]))[0]).toBeUndefined();
  });

  test("bidi and zero-width characters never reach the parsed text", () => {
    expect(parseDiff(hunkDiff("a.ts", ["+const ok = 1; // \u202e\u200b"]))[0]!.hunks[0]!.lines[0]!.text).not.toMatch(/[\u202e\u200b]/);
  });

  test("a rename with a mode change is not collapsed as a plain rename", () => {
    const text = ["diff --git a/o.sh b/n.sh", "old mode 100755", "new mode 100644", "similarity index 100%", "rename from o.sh", "rename to n.sh", ""].join("\n");
    expect(analyze(parseDiff(text)).map((f) => f.noise)).toEqual([Noise.Mode]);
  });

  test("a bare quoted line is an import only inside a Go import block", () => {
    expect(noises(hunkDiff("a.go", [" want := []string{", '-\t"alpha",', '+\t"beta",', " }"]))).toEqual([undefined]);
  });

  test("control characters in file text never reach the parsed text", () => {
    expect(parseDiff(hunkDiff("a.ts", ["+run(\u001b[8m1);"]))[0]!.hunks[0]!.lines[0]!.text).not.toContain("\u001b");
  });

  test("comments", () => {
    expect(noises(hunkDiff("a.ts", ["+// explain", "+/** doc */"]))).toEqual([Noise.Comments]);
    expect(noises(hunkDiff("a.py", ["+# explain"]))).toEqual([Noise.Comments]);
    expect(noises(hunkDiff("a.ts", ["+// explain", "+run();"]))).toEqual([undefined]);
  });

  test("`keep` shows a noise kind anyway", () => {
    const [f] = analyze(parseDiff(hunkDiff("a.ts", ["+// explain"])), { keep: new Set([Noise.Comments]) });
    const part = f!.hunks[0]!.parts[0]!;

    if (part.context) throw new Error("expected a change");
    expect(part.noise).toBeUndefined();
  });

  test("generated files, pure renames and mode changes are whole-file noise", () => {
    const text = [hunkDiff("bun.lock", ["-a", "+b"]), "diff --git a/o.ts b/n.ts", "similarity index 100%", "rename from o.ts", "rename to n.ts", "diff --git a/x.sh b/x.sh", "old mode 100644", "new mode 100755", ""].join("\n");
    expect(analyze(parseDiff(text)).map((f) => f.noise)).toEqual([Noise.Generated, Noise.Renamed, Noise.Mode]);
  });
});

describe("importTarget", () => {
  test("names the module", () => {
    expect(importTarget('import { a } from "zod";')).toBe("zod");
    expect(importTarget("from os import path")).toBe("os");
    expect(importTarget("use std::io;")).toBe("std::io");
    expect(importTarget("#include <stdio.h>")).toBe("stdio.h");
    expect(importTarget("  useState,")).toBe("useState");
  });
});