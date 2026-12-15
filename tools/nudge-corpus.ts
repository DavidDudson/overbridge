/**
 * The differential oracle for the nudges in `crates/ob-hook`: runs the real TypeScript read, cd, REPL-chain, zero-comments, comment
 * and missing-path code over pinned cases and records what they return. `crates/ob-hook/src/corpus_tests.rs` replays the file and must
 * produce the same values, advice text included. Regenerate with `just rust-nudge-corpus` after a deliberate change to read-nudge.ts,
 * repl-chain-nudge.ts, zero-comments-nudge.ts, comment-detect.ts or missing-path.ts, together with the Rust port.
 */
import { mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { addedComments } from "../src/comment-detect";
import type { JsonValue } from "../src/json";
import { cdAdvice, pathsInOutput, readAdviceFor, scan, segments, type ReadState } from "../src/read-nudge";
import { chainAdviceFor } from "../src/repl-chain-nudge";
import { missingPath, nearest, type PathFs, type PathScope } from "../src/missing-path";
import { shellView } from "../src/shell-view";
import { zeroCommentsAdvice, zeroCommentsMarker } from "../src/zero-comments-nudge";

const READS: string[] = [
  "cat src/a.ts", "cat -n src/a.ts", "head -n 40 src/a.ts", "head -20 src/a.ts", "head src/a.ts", "tail -n 30 src/a.ts", "sed -n '10,20p' src/a.ts",
  "sed -n 5p src/a.ts", "sed -n '120,180p' ./src/a.ts", "cd x && cat a.ts", "tail -n +100 src/a.ts", "sed -n '20,10p' src/a.ts", "cat a.ts b.ts",
  "sed -n '3,9p' f.ts", "sed -n '1p;5p' a.ts", "cat a.json | jq .x", "git log | head -20", "head -5", "cat a.ts > b.ts", "cat <<EOF > f\nbody\nEOF",
  "tail -f app.log", "tail -fn 20 app.log", "head -c 100 a.bin", "sed -i 's/a/b/' a.ts", "sed -n 's/a/b/p' a.ts", "sed 's/a/b/' a.ts",
  "sed -n '/x/d' a.ts", "git show HEAD | sed -n '1,5p'", "sed -n -f s.sed a.ts", "cat -", "cat <src/a.ts", "sed -ne '1,5p' a.ts", "cat src/*.ts", "cat $FILE",
  "ls -la src", "echo 'cat a.ts'", "git commit -m 'cat a.ts and head b.ts'", "git commit -F - <<EOF\ncat a.ts\nEOF",
  "rg -n foo src/a.ts && sed -n '40,60p' src/a.ts", "grep -n foo src/a.ts; sed -n 1,3p src/a.ts", "grep -e foo -m 3 src/a.ts && sed -n 1,3p src/a.ts",
  "rg -g '*.ts' foo src/a.ts; sed -n 1,3p src/a.ts", "cat a.txt | sed 's/x/; cat b.ts; /'", "sed -n '1p;5p' a.ts && cat b.ts",
  "cd repo-a && rg -n foo src/a.ts; cd ../repo-b && sed -n '10,20p' src/a.ts", "cd repo-a && rg -n foo src/a.ts; sed -n '10,20p' src/a.ts",
  "bash -c 'sed -n 10,20p src/a.ts'", "sh -c \"cat src/a.ts\"", "bash -c 'cd x && head -n 5 a.ts'", "cd x && bash -lc 'tail -n 30 a.ts'",
  "bash -c 'rg -n foo src'", "bash -c 'ls -la'", "bash -c 'cat a.ts\ncat b.ts'", "bash -c 'cat a.ts' > b.ts", "bash -c 'cat a.ts' | wc -l", "bash -c 'cat a.ts' _ extra",
  "bash -c 'cd x' && rg -n foo a.ts", "sleep 30", "sleep 0.5", "sleep 1", "sleep 1.5", "sleep 2m", "sleep 0.99s", "sleep", "do sleep 5", "python3 -c 'print(1)'", "python3 - <<EOF\nprint(1)\nEOF", "python3 script.py",
  "gh api graphql -f query='{ reviewThreads }'", "gh api repos/o/r/pulls/5/comments", "gh api repos/o/r/issues", "git status --short", "git status -s", "git status",
  "gh run view 123 --log-failed", "gh run view 123 --json status", "gh run view 123", "cat a.ts && sleep 10",
];

const PRIORS: string[][] = [[], ["src/a.ts"], ["repo-a/src/a.ts"]];

const OUTPUTS = ["", "src/a.ts:12:foo\nsrc/b.ts:3:foo", "src/a.ts:1:x\nsrc/b.ts:2:y\nplain text here\nsrc/c.ts-4-ctx"];

const CDS: [string, string][] = [
  ["cd /w/app && ls", "/w/app"], ["cd /w/app/ && ls", "/w/app"], ["cd src && ls", "/w/app"], ["cd src && ls", ""], ["cd /w/other && ls", "/w/app"], ["cd /w/app", "/w/app"],
  ["cd $X && ls", "/w/app"], ["cd - && ls", "/w/app"], ["cd -- /w/app && ls", "/w/app"], ["cd '/w/app' && ls", "/w/app"], ["ls && cd /w/app", "/w/app"], ["cd . && ls", "/w/app"], ["cd .. && ls", "/w/app/x"],
];

const STORE_RUNS: { cmd: string; stdout: string; at: number }[][] = [
  [{ cmd: "rg -n foo src", stdout: "src/a.ts:12:foo\nsrc/b.ts:3:foo", at: 0 }, { cmd: "sed -n '1,30p' src/b.ts", stdout: "", at: 1000 }],
  [{ cmd: "rg -n foo", stdout: "src/a.ts:12:foo", at: 0 }, { cmd: "sed -n '1,30p' src/a.ts", stdout: "", at: 5 }],
  [{ cmd: "rg -n foo src && sed -n '10,20p' src/a.ts", stdout: "src/a.ts:12:foo", at: 0 }],
  [{ cmd: "sed -n '10,20p' src/b.ts && rg -n foo src", stdout: "src/b.ts:3:foo", at: 0 }],
  [{ cmd: "rg -n foo src/a.ts", stdout: "", at: 0 }, { cmd: "sed -n '1,30p' src/a.ts", stdout: "", at: 301_000 }],
  [{ cmd: "rg -n foo src/a.ts", stdout: "", at: 0 }, { cmd: "sed -n '1,30p' src/a.ts", stdout: "", at: 299_000 }, { cmd: "ls", stdout: "", at: 300_000 }, { cmd: "sed -n '1,30p' src/a.ts", stdout: "", at: 300_001 }],
  Array.from({ length: 25 }, (_, i) => ({ cmd: `rg -n x f${i}.ts`, stdout: "", at: i })),
];

const PATCH = (lines: string[], start = 1) => `@@ -${start},1 +${start},${lines.length} @@\n${lines.join("\n")}\n`;

const COMMENTS: [string, string][] = [
  ["a.ts", PATCH([" keep", "+// note"])], ["a.ts", PATCH(["+const x = 1;"])], ["a.ts", PATCH(["+const x = 1; // trailing"])], ["a.ts", PATCH(["+const u = 'http://x';"])],
  ["a.ts", PATCH(["+/* open", "+ * body", "+ */", "+const y = 2;"])], ["a.ts", PATCH(["+// @ts-ignore", "+const z = 3;"])], ["a.ts", PATCH(["+// eslint-disable-next-line", "+f();"])],
  ["a.py", PATCH(["+# note", "+x = 1  # trailing"])], ["a.py", PATCH(["+#!/usr/bin/env python3", "+# noqa: E501"])], ["a.sh", PATCH(["+#!/bin/sh", "+echo hi # trailing"])],
  ["a.md", PATCH(["+<!-- note -->", "+text"])], ["a.md", PATCH(["+text"])], ["README.md", PATCH(["+text"])], ["docs/guide.txt", PATCH(["+text"])], ["CHANGELOG.md", PATCH(["+- item"])],
  ["a.sql", PATCH(["+-- note", "+select 1;"])], ["a.rs", PATCH(["+/// doc", "+fn f() {}"])], ["a.rs", PATCH(["+let s = \"//\";"])],
  ["a.ts", PATCH(["+// Copyright 2024 Acme", "+const x = 1;"])], ["a.ts", PATCH(["+// SPDX-License-Identifier: MIT", "+// body"])], ["a.ts", PATCH(["+// @generated", "+const x = 1;"])],
  ["a.ts", PATCH(["+const a = 1;", "+const b = 2;", "+const c = 3;", "+const d = 4;", "+const e = 5;", "+const f = 6;", "+const g = 7;", "+const h = 8;", "+const i = 9;", "+const j = 10;", "+// late Copyright 2024"])],
  ["bun.lock", PATCH(["+# x"])], ["dist/a.js", PATCH(["+// x"])], ["node_modules/p/i.js", PATCH(["+// x"])], ["package-lock.json", PATCH(["+// x"])], ["a.min.js", PATCH(["+// x"])],
  ["a.unknown", PATCH(["+// x"])], ["Makefile", PATCH(["+# x"])], ["Dockerfile", PATCH(["+# x"])], [".gitignore", PATCH(["+# x"])], ["a.nix", PATCH(["+# x", "+{ }"])],
  ["a.ts", "@@ -1,2 +1,3 @@\n keep\n-old\n+// x\n+new\n\\ No newline at end of file\n"], ["a.ts", "@@ -3 +10,2 @@\n ctx\n+// at ten\n@@ -30 +40 @@\n+// at forty\n"],
  ["a.ts", "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1 +1,2 @@\n keep\n+// x\n"], ["a.ts", ""], ["a.vue", PATCH(["+<!-- c -->", "+// d"])], ["a.html", PATCH(["+<p>x</p> <!-- c -->"])],
  ["a.ts", PATCH(["+/* one */ const q = 1;"])], ["a.ts", PATCH(["+const t = \"a\" // b"])], ["a.ts", PATCH(["+const t = 'it\\'s' // b"])], ["a.ts", PATCH(["+/*", "+x", "+*/ const k = 1;"])],
];

const FILES = ["/w/ws/repo/src/agent-hook.ts", "/w/ws/repo/src/guard.ts", "/w/ws/repo/README.md", "/w/ws/repo/lib/deep/x.ts"];
const DIRS = ["/w", "/w/ws", "/w/ws/repo", "/w/ws/repo/src", "/w/ws/repo/lib", "/w/ws/repo/lib/deep", "/w/ws/.tmp", "/elsewhere"];

const modelFs = (files: string[], dirs: string[], big = 0): PathFs => {
  const all = [...files, ...dirs, ...Array.from({ length: big }, (_, i) => `/w/ws/repo/big/f${i}.txt`)];

  return {
    exists: (p) => all.includes(p) || (big > 0 && p === "/w/ws/repo/big"),
    list: (p) => all.flatMap((f) => (f.startsWith(p + "/") && !f.slice(p.length + 1).includes("/") ? [f.slice(p.length + 1)] : [])),
  };
};

const SCOPE: PathScope = { cwd: "/w/ws", roots: ["/w/ws", "/w/ws/.tmp"], repos: ["/w/ws/repo"] };

const MISSING: [string, string?][] = [
  ["/w/ws/repo/src/guard.ts"], ["src/guard.ts"], ["/w/ws/repo/src/agent-hooks.ts"], ["/w/ws/repo/docs/README.md"], ["/elsewhere/old/repo/src/guard.ts"], ["/elsewhere/nothing.md"],
  ["/w/ws/repo/nope/deeper/x.ts"], ["/w/ws/repo/src/zzzzzzzz.ts"], ["/w/ws/repo/src/Guard.ts"], ["/w/ws/repo/src/gard.ts"], [""], ["README.md"], ["lib/deep/x.ts"], ["x.ts", "/w/ws/repo/src"],
  ["/w/ws/nothing.txt"], ["/w/ws/.tmp/scratch.txt"], ["/w/ws/repo/big/missing.txt"], ["../repo/src/guard.ts"], ["./src/guard.ts"], ["/w/ws/repo/src/../src/guard.ts"], ["/w/ws/repo/src/guard.ts/"], ["/w/ws/repo/läsmig.md"],
];

const NEAREST: [string, string[]][] = [
  ["guard.ts", ["guard.tx", "other.ts"]], ["Guard.ts", ["guard.ts"]], ["abc", ["abd", "xyz"]], ["abcdef", ["abxxef", "abcxxx"]], ["a", ["b"]], ["a", []], ["name.ts", ["name.ts"]], ["héllo", ["hello"]], ["ab", ["ba"]],
];

const RESPONSES = (path: string, ...added: string[]): JsonValue => ({ filePath: path, structuredPatch: [{ oldStart: 1, oldLines: 1, newStart: 1, newLines: 1 + added.length, lines: [" keep", ...added.map((l) => "+" + l)] }] });

type Zero = { marker: boolean; clear?: boolean; tool?: string; id?: string; rel: string; added: string[]; noResponse?: boolean };

const ZERO_RUNS: Zero[][] = [
  [{ marker: false, id: "1", rel: "a.ts", added: ["// x"] }],
  [{ marker: true, id: "1", rel: "a.ts", added: ["// x"] }, { marker: true, id: "2", rel: "b.ts", added: ["// x", "// y"] }, { marker: true, id: "3", rel: "README.md", added: ["<!-- x -->"] }],
  [{ marker: true, id: "1", rel: "README.md", added: ["text"] }, { marker: true, id: "2", rel: "b.ts", added: ["const x = 1;"] }],
  [{ marker: true, id: "1", rel: "a.ts", added: ["// x"] }, { marker: true, id: "2", rel: "a.ts", added: ["// y"] }, { marker: true, clear: true, id: "3", rel: "a.ts", added: ["// z"] }, { marker: true, id: "4", rel: "a.ts", added: ["// w"] }],
  [{ marker: true, id: "1", tool: "Read", rel: "a.ts", added: ["// x"] }, { marker: true, id: "", rel: "a.ts", added: ["// x"] }, { marker: true, id: "5", rel: "a.ts", added: ["// x"], noResponse: true }],
  [{ marker: true, id: "1", tool: "Write", rel: "c.ts", added: ["// x"] }, { marker: true, id: "2", tool: "MultiEdit", rel: "d.ts", added: ["// x"] }],
];

type Chain = { event: string; tool?: string; ahead?: number };

const CHAINS: Chain[][] = [
  [{ event: "PreToolUse", tool: "REPL" }, ...Array.from({ length: 32 }, () => ({ event: "PostToolUse", tool: "Bash" })), { event: "PostToolUse", tool: "REPL" }],
  [{ event: "PreToolUse", tool: "REPL" }, ...Array.from({ length: 29 }, () => ({ event: "PostToolUse", tool: "Bash" })), { event: "PostToolUseFailure", tool: "Bash" }, { event: "PostToolUse", tool: "Bash" }],
  [...Array.from({ length: 5 }, () => ({ event: "PostToolUse", tool: "Bash" }))],
  [{ event: "PreToolUse", tool: "REPL" }, { event: "PostToolUse", tool: "Bash", ahead: 11 * 60_000 }, { event: "PostToolUse", tool: "Bash" }],
  [{ event: "PreToolUse", tool: "REPL" }, ...Array.from({ length: 30 }, () => ({ event: "PostToolUse", tool: "Bash" })), { event: "PreToolUse", tool: "REPL" }, ...Array.from({ length: 30 }, () => ({ event: "PostToolUse", tool: "Bash" }))],
  [{ event: "PreToolUse", tool: "REPL" }, ...Array.from({ length: 12 }, () => ({ event: "PostToolUse", tool: "Bash" })), { event: "UserPromptSubmit" }, { event: "PostToolUse", tool: "Bash" }],
  [{ event: "PreToolUse", tool: "REPL" }, { event: "Stop" }, { event: "PostToolUse", tool: "Bash" }],
  [{ event: "PreToolUse", tool: "Bash" }, { event: "PostToolUse", tool: "Read" }, { event: "Notification" }],
];

const readOut = (cmd: string, prior: string[], output: string[]) => {
  const s = scan(shellView(cmd), prior, output);

  return { advice: s.advice ?? null, searched: [...s.searched], ran: s.ran };
};

export function build() {
  const dir = mkdtempSync(join(tmpdir(), "nudge-corpus-"));
  const saved = { root: process.env.OVERBRIDGE_ROOT, name: process.env.OVERBRIDGE_NAME };

  process.env.OVERBRIDGE_ROOT = dir;
  process.env.OVERBRIDGE_NAME = "w";

  try {
    const read = READS.flatMap((cmd) => PRIORS.flatMap((prior) => OUTPUTS.map((o) => ({ cmd, prior, output: pathsInOutput(o), out: readOut(cmd, prior, pathsInOutput(o)) }))));

    const store = STORE_RUNS.map((run) => {
      let state: ReadState | undefined;
      let now = 0;
      const deps = { load: () => state, save: (s: ReadState) => void (state = s), now: () => now, windowMs: 300_000 };

      const out = run.map((step) => {
        now = step.at;

        return readAdviceFor(shellView(step.cmd), step.stdout, deps) ?? null;
      });

      return { run, out, state: state ?? null };
    });

    const chain = CHAINS.map((ops, n) => {
      const d = join(dir, `chain${n}`);
      const out = ops.map((op) => chainAdviceFor(op.event, op.tool, d, "w", Date.now() + (op.ahead ?? 0)) ?? null);
      let size: number | null = null;

      try {
        size = statSync(join(d, "w.chain")).size;
      } catch {
        // no chain file
      }

      return { ops, out, size };
    });

    const zero = ZERO_RUNS.map((ops, n) => {
      const meta = join(dir, `zero${n}`);

      mkdirSync(join(meta, "agent"), { recursive: true });

      const out = ops.map((op) => {
        if (op.marker) writeFileSync(zeroCommentsMarker(meta, "w"), "");

        if (op.clear) rmSync(join(meta, "agent", "w.zero-comments.seen.json"), { force: true });

        const path = join(dir, "w", op.rel);

        return zeroCommentsAdvice(meta, "w", op.tool ?? "Edit", op.id, { file_path: path }, op.noResponse ? undefined : RESPONSES(path, ...op.added)) ?? null;
      });

      return { root: "<root>", ops, out: out.map((o) => (o === null ? null : o.split(dir).join("<root>"))) };
    });

    return {
      read,
      cd: CDS.map(([cmd, cwd]) => ({ cmd, cwd, out: cdAdvice(shellView(cmd), cwd) ?? null })),
      segments: READS.map((cmd) => ({ cmd, out: segments(cmd) })),
      store,
      chain,
      comments: COMMENTS.map(([path, patch]) => ({ path, patch, out: addedComments(path, patch) })),
      zero,
      nearest: NEAREST.map(([name, entries]) => ({ name, entries, out: nearest(name, entries) ?? null })),
      missing: MISSING.map(([path, cwd]) => ({ path, cwd: cwd ?? null, big: path.includes("big/") ? 600 : 0, out: missingPath(path, { ...SCOPE, cwd: cwd ?? SCOPE.cwd }, modelFs(FILES, DIRS, path.includes("big/") ? 600 : 0)) ?? null })),
    };
  } finally {
    saved.root === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved.root);
    saved.name === undefined ? delete process.env.OVERBRIDGE_NAME : (process.env.OVERBRIDGE_NAME = saved.name);
    rmSync(dir, { recursive: true, force: true });
  }
}

/** One case per line, so a changed case shows as a one-line diff. */
export function render(corpus: ReturnType<typeof build>): string {
  const sections = Object.entries(corpus).map(([k, cases]) => `${JSON.stringify(k)}:[\n${cases.map((c) => JSON.stringify(c)).join(",\n")}\n]`);

  return `{\n${sections.join(",\n")}\n}\n`;
}

export const CORPUS_PATH = new URL("../proto/fixtures/nudge/corpus.json", import.meta.url);

if (import.meta.main) {
  mkdirSync(new URL(".", CORPUS_PATH).pathname, { recursive: true });
  writeFileSync(CORPUS_PATH, render(build()));
}
