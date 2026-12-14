/**
 * Records what the TypeScript focused diff makes of a corpus of diffs, for the Rust port's golden test.
 * Run `bun crates/ob-diff/tests/golden/generate.ts` from the repo root; it rewrites cases.json next to it.
 */

import { analyze, focusedDiff, focusedStats, Noise, parseDiff, sideRows, type AnalyzedFile, type FileFacts, type FocusOptions, type SideRow } from "../../../../src/focused-diff";
import type { Token } from "../../../../src/focused-rules";

interface FactsJson {
  oldChanged: number[];
  newChanged: number[];
  oldComment: number[];
  newComment: number[];
  oldTokens?: Record<string, Token[]>;
  newTokens?: Record<string, Token[]>;
}

interface OptionsJson {
  keep?: string[];
  hideImports?: boolean;
  context?: number;
  maxWholeFileLines?: number;
  generated?: string[];
  facts?: Record<string, FactsJson>;
}

interface Case {
  name: string;
  diff: string;
  options: OptionsJson;
  focused: string;
  stats: string;
  rows: SideRowJson[][];
}


type SideCellsJson = { left?: { text: string; removed: boolean }; right?: { text: string; added: boolean } };

type SideRowJson = { note: string } | SideCellsJson;

const lineMap = (m: Record<string, Token[]> | undefined): Map<number, Token[]> | undefined => (m ? new Map(Object.entries(m).map(([k, v]): [number, Token[]] => [Number(k), v])) : undefined);

function toFacts(f: FactsJson): FileFacts {
  return { oldChanged: new Set(f.oldChanged), newChanged: new Set(f.newChanged), oldComment: new Set(f.oldComment), newComment: new Set(f.newComment), oldTokens: lineMap(f.oldTokens), newTokens: lineMap(f.newTokens) };
}

function toOptions(o: OptionsJson): FocusOptions {
  const out: FocusOptions = { hideImports: o.hideImports, context: o.context, maxWholeFileLines: o.maxWholeFileLines, generated: o.generated };

  if (o.keep) {
    // SAFETY: the corpus writes only Noise kind names into `keep`; the TS test inputs it mirrors use the same literals.
    const kinds = o.keep.map((k) => k as Noise);

    out.keep = new Set(kinds);
  }

  if (o.facts) out.facts = new Map(Object.entries(o.facts).map(([p, f]): [string, FileFacts] => [p, toFacts(f)]));

  return out;
}

/** A one-hunk diff for `path` from raw body lines (each starting with ` `, `-` or `+`). */
function hunkDiff(path: string, body: string[]): string {
  const old = body.filter((l) => l[0] !== "+").length;
  const now = body.filter((l) => l[0] !== "-").length;

  return [`diff --git a/${path} b/${path}`, "index 111..222 100644", `--- a/${path}`, `+++ b/${path}`, `@@ -1,${old} +1,${now} @@`, ...body, ""].join("\n");
}

function newFile(path: string, lines: string[]): string {
  return [`diff --git a/${path} b/${path}`, "new file mode 100644", "index 000..222", "--- /dev/null", `+++ b/${path}`, `@@ -0,0 +1,${lines.length} @@`, ...lines.map((l) => `+${l}`), ""].join("\n");
}

function deletedFile(path: string, lines: string[]): string {
  return [`diff --git a/${path} b/${path}`, "deleted file mode 100644", "index 222..000", `--- a/${path}`, "+++ /dev/null", `@@ -1,${lines.length} +0,0 @@`, ...lines.map((l) => `-${l}`), ""].join("\n");
}

const cases: Array<[string, string, OptionsJson]> = [];
const add = (name: string, diff: string, options: OptionsJson = {}) => cases.push([name, diff, options]);

const body = (n: number, f: (i: number) => string): string[] => Array.from({ length: n }, (_, i) => f(i));

add("format-ts", hunkDiff("a.ts", [" const a = 1;", "-const b = {x:1,y:2,};", "+const b = { x: 1, y: 2 };", " const c = 'q';", "-let d = 'x'", '+let d = "x";', " end();"]));

add("format-reflow", hunkDiff("a.ts", ["-foo(a, b, c);", "+foo(", "+  a,", "+  b,", "+  c,", "+);", " tail();"]));

add("real-change", hunkDiff("a.ts", [" keep();", "-return a + b;", "+return a - b;", " end();"]));

add("indent-python", hunkDiff("a.py", [" def f():", "-    return 1", "+  return 1", " x = 2"]));

add("indent-yaml", hunkDiff("a.yml", [" a:", "-  b: 1", "+    b: 1", " c: 2"]));

add("imports-ts", hunkDiff("a.ts", ['-import { a } from "a";', '+import { b } from "b";', '+import c from "c";', " code();"]));

add("imports-reorder", hunkDiff("a.ts", ['-import b from "b";', '-import a from "a";', '+import a from "a";', '+import b from "b";', " code();"]));

add("imports-braces", hunkDiff("a.ts", [" import {", "   a,", "+  b,", "   c,", ' } from "m";', " code();"]), { hideImports: true });

add("imports-mixed", hunkDiff("a.ts", ['-import { a } from "a";', "-const x = 1;", '+import { b } from "b";', "+const x = 2;", " code();"]), { hideImports: true });

add("imports-mixed-shown", hunkDiff("a.ts", ['-import { a } from "a";', "-const x = 1;", '+import { b } from "b";', "+const x = 2;", " code();"]));

add("imports-rust", hunkDiff("a.rs", ["-use std::fs;", "+use std::io;", "+use std::path::{Path, PathBuf};", " fn main() {}"]));

add("imports-py", hunkDiff("a.py", ["-from a import b", "+from c import d", "+import os", " x = 1"]));

add("imports-go", hunkDiff("a.go", [" import (", '-\t"fmt"', '+\t"os"', '+\tf "fmt"', " )", " func main() {}"]));

add("imports-java", hunkDiff("A.java", ["-import a.b.C;", "+import a.b.D;", " class A {}"]));

add("imports-c", hunkDiff("a.c", ["-#include <stdio.h>", '+#include "x.h"', " int main() {}"]));

add("go-bare-quoted", hunkDiff("a.go", ['-\t"x"', '+\t"y"', " func f() {}"]));

add("moved-run", hunkDiff("a.ts", [" start();", "-const alphaBetaGamma = compute(alpha, beta);", "-const deltaEpsilon = compute(delta, epsilon);", "-const zetaEtaTheta = compute(zeta, eta, theta);", " middle();", "+const alphaBetaGamma = compute(alpha, beta);", "+const deltaEpsilon = compute(delta, epsilon);", "+const zetaEtaTheta = compute(zeta, eta, theta);", " end();"]));

add("moved-short", hunkDiff("a.ts", [" start();", "-return x;", "-}", "-break;", " middle();", "+return x;", "+}", "+break;", " end();"]));

add("moved-edit", hunkDiff("a.ts", [" start();", "-const alphaBetaGamma = compute(alpha, beta);", "-const deltaEpsilon = compute(delta, epsilon);", "-const zetaEtaTheta = compute(zeta, eta, theta);", " middle();", "+const alphaBetaGamma = compute(alpha, beta);", "+const deltaEpsilon = compute(delta, epsilon, extra);", "+const zetaEtaTheta = compute(zeta, eta, theta);", " end();"]));

add("moved-two-long", hunkDiff("a.ts", [" start();", "-const alphaBetaGamma = compute(alpha, beta);", "-const deltaEpsilon = compute(delta, epsilon);", "-x();", " middle();", "+const alphaBetaGamma = compute(alpha, beta);", "+const deltaEpsilon = compute(delta, epsilon);", "+x();", " end();"]));

add("moved-key-15", hunkDiff("a.ts", [" start();", "-x = aaaaaaaaaa1;", "-x = aaaaaaaaaa2;", "-x = aaaaaaaaaa3;", " middle();", "+x = aaaaaaaaaa1;", "+x = aaaaaaaaaa2;", "+x = aaaaaaaaaa3;", " end();"]));

add("moved-key-16", hunkDiff("a.ts", [" start();", "-x = aaaaaaaaaaa1;", "-x = aaaaaaaaaaa2;", "-x = aaaaaaaaaaa3;", " middle();", "+x = aaaaaaaaaaa1;", "+x = aaaaaaaaaaa2;", "+x = aaaaaaaaaaa3;", " end();"]));

add("comments-ts", hunkDiff("a.ts", [" code();", "-// old note", "+// new note", "+// more", " code();"]));

add("comments-block", hunkDiff("a.ts", [" /**", "-  * old", "+  * new", "  */", " code();"]));

add("comments-directive", hunkDiff("a.ts", [" code();", "-// eslint-disable-next-line", "+// eslint-disable-line", " code();"]));

add("comments-py", hunkDiff("a.py", [" x = 1", "-# one", "+# two", " y = 2"]));

add("comment-out", hunkDiff("a.ts", ["-foo();", "-bar();", "+// foo(); bar();", " end();"]));

add("join-return", hunkDiff("a.ts", ["-return", "-  value;", "+return value;", " end();"]));

add("star-lines", hunkDiff("a.ts", [" /*", "- * one", "+ * two", " */", " code();"]));

add("hidden-chars", hunkDiff("a.ts", ["-const a = 'x\u{202e}y';", "+const a = 'x\u{200b}y\x1b[31m';", " end();"]));

add("crlf", hunkDiff("a.ts", ["-const a = 1;\r", "+const a = 2;\r", " end();\r"]));

add("generated-lock", ["diff --git a/bun.lock b/bun.lock", "--- a/bun.lock", "+++ b/bun.lock", "@@ -1,2 +1,2 @@", "-a", "+b", " c", ""].join("\n"));

add("generated-min", hunkDiff("dist/app.min.js", ["-a", "+b"]));

add("generated-header", hunkDiff("src/x.ts", [" // @generated by tool", " keep();", "-a();", "+b();"]));

add("generated-glob", hunkDiff("gen/x.ts", ["-a();", "+b();"]), { generated: ["gen/**"] });

add("generated-brace", hunkDiff("out/x.proto.ts", ["-a();", "+b();"]), { generated: ["out/*.{proto,thrift}.ts"] });

add("tests-added", newFile("src/a.test.ts", body(30, (i) => `test("t${i}", () => {});`)));

add("tests-modified", hunkDiff("src/a.test.ts", ["-a();", "+b();"]));

add("docs", hunkDiff("README.md", ["-old", "+new"]));

add("docs-instruction", hunkDiff("skills/x/SKILL.md", ["-old", "+new"]));

add("docs-claude", hunkDiff("CLAUDE.md", ["-old", "+new"]));

add("added-short", newFile("a.ts", ["const a = 1;", "export {};"]));

add("added-long-ts", newFile("lib/a.ts", ['import x from "x";', "", ...body(40, (i) => (i % 5 === 0 ? `export function f${i}() {` : i % 5 === 4 ? "}" : i % 5 === 1 ? `  // c${i}` : `  return ${i};`))]));

add("added-long-py", newFile("lib/a.py", ["import os", "", ...body(40, (i) => (i % 4 === 0 ? `def f${i}():` : i % 4 === 1 ? "    # note" : `    return ${i}`))]));

add("added-long-yaml", newFile("lib/a.yml", body(40, (i) => (i % 3 === 0 ? `k${i}:` : `  v${i}: ${i}`))));

add("added-flat", newFile("lib/a.txt", body(30, (i) => `line ${i}`)), { maxWholeFileLines: 5 });

add("deleted-long", deletedFile("lib/b.ts", body(30, (i) => `const x${i} = ${i};`)));

add("binary", ["diff --git a/x.png b/x.png", "index 111..222 100644", "Binary files a/x.png and b/x.png differ", ""].join("\n"));

add("mode-only", ["diff --git a/run.sh b/run.sh", "old mode 100644", "new mode 100755", ""].join("\n"));

add("rename-pure", ["diff --git a/old.ts b/new.ts", "similarity index 100%", "rename from old.ts", "rename to new.ts", ""].join("\n"));

add("rename-mode", ["diff --git a/old.ts b/new.ts", "old mode 100644", "new mode 100755", "similarity index 100%", "rename from old.ts", "rename to new.ts", ""].join("\n"));

add("rename-edit", ["diff --git a/old.ts b/new.ts", "similarity index 90%", "rename from old.ts", "rename to new.ts", "--- a/old.ts", "+++ b/new.ts", "@@ -1,2 +1,2 @@", "-a();", "+b();", " c();", ""].join("\n"));

add("rename-keep", ["diff --git a/old.ts b/new.ts", "similarity index 100%", "rename from old.ts", "rename to new.ts", ""].join("\n"), { keep: ["renamed"] });

add("keep-format", hunkDiff("a.ts", ["-let a = 'x'", '+let a = "x";']), { keep: ["format"] });

add("repeated-3", ["a", "b", "c"].map((n) => hunkDiff(`src/${n}.ts`, ["-oldCall();", "+newCall();"])).join(""));

add("repeated-2", ["a", "b"].map((n) => hunkDiff(`src/${n}.ts`, ["-oldCall();", "+newCall();"])).join(""));

add("repeated-keep", ["a", "b", "c"].map((n) => hunkDiff(`src/${n}.ts`, ["-oldCall();", "+newCall();"])).join(""), { keep: ["repeated"] });

add("context-0", hunkDiff("a.ts", [" a1();", " a2();", " a3();", "-x();", "+y();", " b1();", " b2();", " b3();"]), { context: 0 });

add("context-5", hunkDiff("a.ts", body(12, (i) => ` c${i}();`).concat(["-x();", "+y();"], body(12, (i) => ` d${i}();`))), { context: 5 });

add("no-newline", ["diff --git a/a.ts b/a.ts", "--- a/a.ts", "+++ b/a.ts", "@@ -1 +1 @@", "-a", "\\ No newline at end of file", "+b", "\\ No newline at end of file", ""].join("\n"));

add("multi-hunk", ["diff --git a/a.ts b/a.ts", "--- a/a.ts", "+++ b/a.ts", "@@ -1,3 +1,3 @@ fn one", " a", "-b", "+c", " d", "@@ -20,3 +20,3 @@ fn two", " a", "-let q = 'x'", '+let q = "x";', " d", ""].join("\n"));

add("empty", "");

add("garbage", "hello\nworld\n");

const tok = (text: string, kind: string): Token => ({ text, kind });
const ctx = (n: number): string[] => body(n, (i) => ` c${i}();`);

const renameBody: string[] = [];
const renameOld: Record<string, Token[]> = {};
const renameNew: Record<string, Token[]> = {};
const renameLines: number[] = [];
let ln = 0;

for (const i of [0, 1, 2]) {
  renameBody.push(...ctx(3));
  ln += 4;
  renameBody.push(`-use(oldName, ${i});`, `+use(newName, ${i});`);
  renameOld[String(ln)] = [tok("oldName", "normal")];
  renameNew[String(ln)] = [tok("newName", "normal")];
  renameLines.push(ln);
}

renameBody.push(...ctx(3));

const renameFacts = (lines: number[]): FactsJson => ({ oldChanged: lines, newChanged: lines, oldComment: [], newComment: [], oldTokens: renameOld, newTokens: renameNew });

add("facts-identifiers", hunkDiff("a.ts", renameBody), { facts: { "a.ts": renameFacts(renameLines) } });

add("facts-identifiers-keep", hunkDiff("a.ts", renameBody), { keep: ["identifiers"], facts: { "a.ts": renameFacts(renameLines) } });

const thrBody: string[] = [];
const thrNew: Record<string, Token[]> = {};
const thrOld: Record<string, Token[]> = {};
const thrLines: number[] = [];
let tl = 0;

for (const i of [0, 1, 2, 3]) {
  thrBody.push(...ctx(2));
  tl += 3;
  thrBody.push(`-call${i}(a);`, `+call${i}(a, target);`);
  thrOld[String(tl)] = [];
  thrNew[String(tl)] = [tok(",", "delimiter"), tok("target", "normal")];
  thrLines.push(tl);
}

add("facts-threaded", hunkDiff("a.ts", thrBody), { facts: { "a.ts": { oldChanged: thrLines, newChanged: thrLines, oldComment: [], newComment: [], oldTokens: thrOld, newTokens: thrNew } } });

add("facts-modifiers", hunkDiff("a.ts", [" a();", "-const x = 1;", "+export const x = 1;", " b();"]), { facts: { "a.ts": { oldChanged: [], newChanged: [2], oldComment: [], newComment: [], oldTokens: { "2": [] }, newTokens: { "2": [tok("export", "keyword")] } } } });

add("facts-format-verdict", hunkDiff("a.ts", [" a();", "-const  x = 1;", "+const x = 1;", " b();"]), { facts: { "a.ts": { oldChanged: [], newChanged: [], oldComment: [], newComment: [] } } });

add("facts-comment-verdict", hunkDiff("a.ts", [" a();", "-// old", "+// new", " b();"]), { facts: { "a.ts": { oldChanged: [2], newChanged: [2], oldComment: [2], newComment: [2] } } });

add("facts-comment-directive", hunkDiff("a.ts", [" a();", "-// eslint-disable-next-line", "+// eslint-disable-line", " b();"]), { facts: { "a.ts": { oldChanged: [2], newChanged: [2], oldComment: [2], newComment: [2] } } });

add("facts-layout-trim", hunkDiff("a.ts", [" a();", "-foo(a,", "-    b);", "+foo(a, c);", "+bar(", "+  1);", " b();"]), { facts: { "a.ts": { oldChanged: [3], newChanged: [2], oldComment: [], newComment: [] } } });

add("facts-layout-trim-side", hunkDiff("a.ts", [" a();", "-foo(a,", "-    b);", "+foo(a, c);", "+bar(", "+  1);", " b();"]), { context: 1, facts: { "a.ts": { oldChanged: [3], newChanged: [2], oldComment: [], newComment: [] } } });

add("facts-imports-hidden", hunkDiff("a.ts", ['-import { a } from "a";', "-const x = 1;", '+import { b } from "b";', "+const x = 2;", " code();"]), { hideImports: true, facts: { "a.ts": { oldChanged: [1, 2], newChanged: [1, 2], oldComment: [], newComment: [], oldTokens: { "1": [], "2": [tok("1", "normal")] }, newTokens: { "1": [], "2": [tok("2", "normal")] } } } });

const mirrorFiles = [
  hunkDiff("src/config.ts", [" a();", "-const retries = 1;", "+const retries = 2;", " b();"]),
  hunkDiff("config.schema.json", [" {", '-  "retries": 1,', '+  "retries": 2,', " }"]),
];

add("facts-mirrors", mirrorFiles.join(""), {
  facts: {
    "src/config.ts": { oldChanged: [2], newChanged: [2], oldComment: [], newComment: [], oldTokens: { "2": [tok("retries", "normal")] }, newTokens: { "2": [tok("retries", "normal")] } },
    "config.schema.json": { oldChanged: [2], newChanged: [2], oldComment: [], newComment: [], oldTokens: { "2": [tok('"retries"', "string")] }, newTokens: { "2": [tok('"retries"', "string")] } },
  },
});

/** Real diffs from this repo's history: whatever the code and prose of the last commits look like. */
function history(limit: number): Array<[string, string]> {
  const log = Bun.spawnSync(["git", "log", "--format=%H", "-n", "120", "--no-merges", "--", "src", "docs"]).stdout.toString().trim().split("\n");
  const found: Array<[string, string]> = [];

  for (const sha of log) {
    if (found.length >= limit) break;
    const diff = Bun.spawnSync(["git", "diff", "-M", "--no-color", "-U3", `${sha}^`, sha, "--", "src", "docs", "test"]).stdout.toString();
    const size = diff.split("\n").length;

    if (size > 60 && size < 900) found.push([`history-${sha.slice(0, 8)}`, diff]);
  }

  return found;
}

for (const [name, diff] of history(5)) {
  add(name, diff);
  add(`${name}-imports`, diff, { hideImports: true });
}

const rowJson = (r: SideRow): SideRowJson => {
  if ("note" in r) return { note: r.note };
  const out: SideCellsJson = {};

  if (r.left) out.left = { text: r.left.text, removed: r.left.removed };

  if (r.right) out.right = { text: r.right.text, added: r.right.added };

  return out;
};

const out: Case[] = cases.map(([name, diff, options]) => {
  const opts = toOptions(options);
  const files: AnalyzedFile[] = analyze(parseDiff(diff), opts);

  return {
    name,
    diff,
    options,
    focused: focusedDiff(diff, opts),
    stats: focusedStats(diff, opts),
    rows: files.map((f) => sideRows(f, options.maxWholeFileLines ?? 20, options.context ?? 2).map(rowJson)),
  };
});

await Bun.write(new URL("./cases.json", import.meta.url), `${JSON.stringify(out, null, 1)}\n`);

console.log(`wrote ${out.length} cases`);
