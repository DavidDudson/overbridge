import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cdAdvice, cdHookAdvice, fileRead, hookAdvice, pathsInOutput, readAdviceFor, readNudge, readNudgeStore, scan, segments, type ReadDeps, type ReadState } from "../src/read-nudge";
import { shellView } from "../src/shell-view";

const advise = (cmd: string, prior: string[] = []) => readNudge(shellView(cmd), prior);

describe("plain reads of a file", () => {
  test.each([
    ["cat src/a.ts", "cat", "Read `src/a.ts`"],
    ["cat -n src/a.ts", "cat", "Read `src/a.ts`"],
    ["head -n 40 src/a.ts", "head", "offset 1, limit 40"],
    ["head -20 src/a.ts", "head", "offset 1, limit 20"],
    ["head src/a.ts", "head", "limit 10"],
    ["tail -n 30 src/a.ts", "tail", "limit 30"],
    ["sed -n '10,20p' src/a.ts", "sed -n", "offset 10, limit 11"],
    ["sed -n 5p src/a.ts", "sed -n", "offset 5, limit 1"],
    ["sed -n '120,180p' ./src/a.ts", "sed -n", "offset 120, limit 61"],
    ["cd x && cat a.ts", "cat", "Read `a.ts`"],
    ["tail -n +100 src/a.ts", "tail", "offset 100"],
    ["sed -n '20,10p' src/a.ts", "sed -n", "limit 1"],
  ])("%s", (cmd, kind, text) => {
    const out = advise(cmd);

    expect(out).toContain("`" + kind + "` only reads");
    expect(out).toContain(text);
    expect(out).toContain("Advice only");
  });

  test("several files", () => {
    expect(advise("cat a.ts b.ts")).toContain("each file");
  });

  test("the file read is named", () => {
    expect(fileRead("sed -n '3,9p' f.ts")).toEqual({ kind: "sed -n", files: ["f.ts"], from: 3, lines: 7 });
  });
});

describe("commands that must not match", () => {
  test.each([
    ["a pipeline that transforms data", "cat a.json | jq .x"],
    ["a pipeline from a command", "git log | head -20"],
    ["head with no file", "head -5"],
    ["a redirect", "cat a.ts > b.ts"],
    ["a heredoc", "cat <<EOF > f\nbody\nEOF"],
    ["a follow", "tail -f app.log"],
    ["a follow combined", "tail -fn 20 app.log"],
    ["bytes", "head -c 100 a.bin"],
    ["a sed edit in place", "sed -i 's/a/b/' a.ts"],
    ["a sed substitution", "sed -n 's/a/b/p' a.ts"],
    ["a sed edit to stdout", "sed 's/a/b/' a.ts"],
    ["sed delete", "sed -n '/x/d' a.ts"],
    ["sed fed by a pipe", "git show HEAD | sed -n '1,5p'"],
    ["sed with a script file", "sed -n -f s.sed a.ts"],
    ["cat of stdin", "cat -"],
    ["a redirect with no space", "cat <src/a.ts"],
    ["a combined sed script flag", "sed -ne '1,5p' a.ts"],
    ["a glob", "cat src/*.ts"],
    ["a variable", "cat $FILE"],
    ["an unrelated command", "ls -la src"],
    ["prose in an echo", "echo 'cat a.ts'"],
    ["prose in a commit message", "git commit -m 'cat a.ts and head b.ts'"],
    ["a heredoc body", "git commit -F - <<EOF\ncat a.ts\nEOF"],
  ])("%s", (_name, cmd) => {
    expect(advise(cmd)).toBeUndefined();
  });
});

describe("rg then sed -n on the same file", () => {
  test("in one command", () => {
    const out = advise("rg -n foo src/a.ts && sed -n '40,60p' src/a.ts");

    expect(out).toContain("rg -n -C 10 <pattern> src/a.ts");
    expect(out).not.toContain("only reads");
  });

  test("in a later call", () => {
    expect(advise("sed -n '40,60p' src/a.ts", ["src/a.ts"])).toContain("rg -n -C");
  });

  test("another file is a plain read", () => {
    expect(advise("sed -n '40,60p' src/b.ts", ["src/a.ts"])).toContain("only reads");
  });

  test("grep counts as a search, and its flag values are not files", () => {
    expect(advise("grep -n foo src/a.ts; sed -n 1,3p src/a.ts")).toContain("rg -n -C");
    expect(advise("grep -e foo -m 3 src/a.ts && sed -n 1,3p src/a.ts")).toContain("rg -n -C");
  });

  test("a search with a pattern flag value is not a file", () => {
    expect(advise("rg -g '*.ts' foo src/a.ts; sed -n 1,3p src/a.ts")).toContain("rg -n -C");
  });
});

describe("separators and directories", () => {
  test("a separator inside quotes does not split a command", () => {
    expect(segments("cat a.txt | sed 's/x/; cat b.ts; /'")).toEqual(["cat a.txt | sed 's/x/; cat b.ts; /'"]);
    expect(segments("sed -n '1p;5p' a.ts && cat b.ts")).toEqual(["sed -n '1p;5p' a.ts", "cat b.ts"]);
  });

  test("a quoted separator in a pipeline gives no advice", () => {
    expect(advise("cat a.txt | sed 's/x/; cat b.ts; /'")).toBeUndefined();
  });

  test("a multi-line sed script with semicolons is still a plain read", () => {
    expect(advise("sed -n '1p;5p' a.ts")).toContain("only reads");
  });

  test("the same relative path in another directory is another file", () => {
    expect(advise("cd repo-a && rg -n foo src/a.ts; cd ../repo-b && sed -n '10,20p' src/a.ts")).toContain("only reads");
    expect(advise("cd repo-a && rg -n foo src/a.ts; sed -n '10,20p' src/a.ts")).toContain("rg -n -C");
  });

  test("a search in a directory is remembered with that directory", () => {
    expect(advise("sed -n '10,20p' src/a.ts", ["repo-a/src/a.ts"])).toContain("only reads");
    expect(advise("cd repo-a && sed -n '10,20p' src/a.ts", ["repo-a/src/a.ts"])).toContain("rg -n -C");
  });
});

describe("the hook's decision", () => {
  const make = () => {
    let state: ReadState | undefined;
    const t = { now: 1_000_000 };
    const deps: ReadDeps = { load: () => state, save: (s) => void (state = s), now: () => t.now, windowMs: 60_000 };

    return { deps, t };
  };

  const run = (cmd: string, out: string, d: ReadDeps) => readAdviceFor(shellView(cmd), out, d);

  test("a search's output names the file a later sed -n reads", () => {
    const { deps } = make();

    expect(run("rg -n foo src", "src/a.ts:12:foo\nsrc/b.ts:3:foo", deps)).toBeUndefined();
    expect(run("sed -n '1,30p' src/b.ts", "", deps)).toContain("rg -n -C");
  });

  test("a search with no file operand is remembered from its output", () => {
    const { deps } = make();

    expect(run("rg -n foo", "src/a.ts:12:foo", deps)).toBeUndefined();
    expect(run("sed -n '1,30p' src/a.ts", "", deps)).toContain("rg -n -C");
  });

  test("output paths count for a read later in the same command, not an earlier one", () => {
    const { deps } = make();

    expect(run("rg -n foo src && sed -n '10,20p' src/a.ts", "src/a.ts:12:foo", deps)).toContain("rg -n -C");
    expect(run("sed -n '10,20p' src/b.ts && rg -n foo src", "src/b.ts:3:foo", make().deps)).toContain("only reads");
  });

  test("a search ages out", () => {
    const { deps, t } = make();

    run("rg -n foo src/a.ts", "", deps);
    t.now += 61_000;

    expect(run("sed -n '1,30p' src/a.ts", "", deps)).toContain("only reads");
  });

  test("a store that cannot load or save still gives the advice", () => {
    const broken: ReadDeps = { load: () => undefined, save: () => void 0, now: () => 0, windowMs: 1 };

    expect(() => run("sed -n '1,3p' a.ts", "", broken)).not.toThrow();
    expect(run("sed -n '1,3p' a.ts", "", broken)).toContain("only reads");
  });

  test("paths come only from match lines", () => {
    expect(pathsInOutput("src/a.ts:1:x\nsrc/b.ts:2:y\nplain text here\nsrc/c.ts-4-ctx")).toEqual(["src/a.ts", "src/b.ts"]);
  });
});

describe("the store file", () => {
  const dir = mkdtempSync(join(tmpdir(), "read-nudge-"));

  test("a file of another shape is read as none, so the next save replaces it", () => {
    mkdirSync(join(dir, "s"), { recursive: true });
    writeFileSync(join(dir, "s", "w.json"), "{}");
    const store = readNudgeStore(join(dir, "s"), "w");

    expect(store.load()).toBeUndefined();
    store.save({ searches: [{ at: 1, files: ["a.ts"] }] });
    expect(store.load()).toEqual({ searches: [{ at: 1, files: ["a.ts"] }] });
    rmSync(dir, { recursive: true, force: true });
  });

  test("the hook entry gives advice, and is silent with the switch set", () => {
    const meta = mkdtempSync(join(tmpdir(), "read-nudge-meta-"));
    const view = shellView("cat src/a.ts");

    expect(hookAdvice(view, "", meta, "w", {})).toContain("only reads");
    expect(hookAdvice(view, "", meta, "w", { OVERBRIDGE_NO_READ_NUDGE: "1" })).toBeUndefined();
    rmSync(meta, { recursive: true, force: true });
  });
});

describe("shell wrappers", () => {
  test.each([
    ["bash -c 'sed -n 10,20p src/a.ts'", "offset 10, limit 11"],
    ["sh -c \"cat src/a.ts\"", "Read `src/a.ts`"],
    ["bash -c 'cd x && head -n 5 a.ts'", "limit 5"],
    ["cd x && bash -lc 'tail -n 30 a.ts'", "limit 30"],
  ])("%s", (cmd, text) => {
    const out = advise(cmd);

    expect(out).toContain(text);
    expect(out).toContain("drop the wrapper");
    expect(out).toContain(".cwd(dir)");
  });

  test("a wrapper around nothing to advise is silent", () => {
    expect(advise("bash -c 'rg -n foo src'")).toBeUndefined();
    expect(advise("bash -c 'ls -la'")).toBeUndefined();
  });

  test("a wrapper is no read of a file by itself", () => {
    expect(fileRead("bash -c 'cat a.ts'")).toBeUndefined();
  });

  test("a multiline script keeps every read", () => {
    const out = advise("bash -c 'cat a.ts\ncat b.ts'");

    expect(out).toContain("Read `a.ts`");
    expect(out).toContain("Read `b.ts`");
  });

  test("a wrapper with outer redirects, pipes or arguments is no plain read", () => {
    expect(advise("bash -c 'cat a.ts' > b.ts")).toBeUndefined();
    expect(advise("bash -c 'cat a.ts' | wc -l")).toBeUndefined();
    expect(advise("bash -c 'cat a.ts' _ extra")).toBeUndefined();
  });

  test("a cd inside a wrapper does not move the outer directory", () => {
    const scanned = scan("bash -c 'cd x' && rg -n foo a.ts", []);

    expect([...scanned.searched]).toEqual(["a.ts"]);
  });

  test("rg then sed -n inside a wrapper", () => {
    expect(advise("bash -c 'rg -n foo src/a.ts && sed -n 40,60p src/a.ts'")).toContain("rg -n -C 10");
  });
});

describe("habits with a native answer", () => {
  test.each([
    ["sleep 30", "Monitor"],
    ["for i in 1 2 3; do gh pr checks; sleep 20; done", "Monitor"],
    ["sleep 1.5; echo waiting", "await sleep(ms)"],
    ["python3 -c 'import json; print(1)'", "Edit tool"],
    ["python3 - <<'EOF'\np = 1\nEOF", "Edit tool"],
    ["sleep 1", "Monitor"],
    ["sleep 2m", "Monitor"],
    ["bash -c 'sleep 30'", "drop the wrapper"],
    ["git status --short", "mcp__overbridge__status"],
    ["git status -sb", "mcp__overbridge__status"],
    ["git status --porcelain", "mcp__overbridge__status"],
    ["gh run view 123 --log-failed", "overbridge ci logs"],
    ["gh run view 123 --log", "overbridge ci logs"],
    ["gh run view 123 --json status,jobs", "overbridge pr-checks"],
    ["gh api graphql -f query='{repository{pullRequest(number:1){reviewThreads(first:50){nodes{id}}}}}'", "overbridge pr context"],
    ["gh api repos/o/r/pulls/304/reviews --jq '.[]'", "overbridge pr context"],
    ["gh api repos/o/r/pulls/304/comments", "overbridge pr context"],
  ])("%s", (cmd, text) => {
    const out = advise(cmd);

    expect(out).toContain(text);
    expect(out).toContain("Advice only");
  });

  test.each([
    ["sleep 0", "sleep 0"],
    ["a sub-second sleep", "sleep 0.5"],
    ["a python script file", "python3 tools/build.py"],
    ["gh run view with no logs or json", "gh run view 123"],
    ["a plain git status", "git status"],
    ["gh api for an unrelated endpoint", "gh api repos/o/r/issues/3"],
    ["a commit message about sleep", "git commit -m 'sleep 30 before retry'"],
    ["echo of python", "echo 'python3 -c x'"],
  ])("%s stays silent", (_name, cmd) => {
    expect(advise(cmd)).toBeUndefined();
  });
});

describe("a cd to the folder the command already runs in", () => {
  const ws = "/w/ws/repo";

  test.each([
    ["cd '/w/ws/repo/' && gh stack top"],
    ["cd /w/ws/repo && git add -A"],
    ["cd . && git status"],
    ["cd /w/ws/repo; overbridge check repo -- tsc"],
  ])("%s gets advice", (cmd) => {
    expect(cdAdvice(shellView(cmd), ws)).toContain("start folder");
  });

  test.each([
    ["cd /w/ws/other && git status"],
    ["cd libs/ui && vitest run a.ts"],
    ["cd /w/ws/repo"],
    ["git status"],
    ["cd $HOME && ls"],
  ])("%s gets none", (cmd) => {
    expect(cdAdvice(shellView(cmd), ws)).toBeUndefined();
  });

  test("OVERBRIDGE_NO_CD_NUDGE turns it off on its own", () => {
    const view = shellView("cd /w/ws/repo && git status");

    expect(cdHookAdvice(view, { CLAUDE_PROJECT_DIR: ws })).toContain("start folder");
    expect(cdHookAdvice(view, { CLAUDE_PROJECT_DIR: ws, OVERBRIDGE_NO_CD_NUDGE: "1" })).toBeUndefined();
    expect(cdHookAdvice(view, { CLAUDE_PROJECT_DIR: ws, OVERBRIDGE_NO_READ_NUDGE: "1" })).toContain("start folder");
  });

  test("an unknown cwd gives none", () => {
    expect(cdAdvice(shellView("cd /w/ws/repo && ls"), "")).toBeUndefined();
  });

  test("the hook joins it with a read's advice", () => {
    const meta = mkdtempSync(join(tmpdir(), "cd-nudge-"));

    try {
      const text = hookAdvice(shellView("cd /w/ws/repo && cat a.ts"), "", meta, "w", { CLAUDE_PROJECT_DIR: ws });

      expect(text).toContain("start folder");
      expect(text).toContain("only reads");
    } finally {
      rmSync(meta, { recursive: true, force: true });
    }
  });
});
