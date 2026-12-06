import { describe, expect, test } from "bun:test";
import { fileRead, pathsInOutput, readAdviceFor, readNudge, type ReadDeps, type ReadState } from "../src/read-nudge";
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

  test("a search with a pattern flag value is not a file", () => {
    expect(advise("rg -g '*.ts' foo src/a.ts; sed -n 1,3p src/a.ts")).toContain("rg -n -C");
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

  test("a search ages out", () => {
    const { deps, t } = make();

    run("rg -n foo src/a.ts", "", deps);
    t.now += 61_000;

    expect(run("sed -n '1,30p' src/a.ts", "", deps)).toContain("only reads");
  });

  test("a failed store gives no advice and no error", () => {
    const deps: ReadDeps = { load: () => undefined, save: () => {}, now: () => 0, windowMs: 1 };

    expect(run("ls", "", deps)).toBeUndefined();
  });

  test("paths come only from match lines", () => {
    expect(pathsInOutput("src/a.ts:1:x\nsrc/b.ts:2:y\nplain text here\nsrc/c.ts-4-ctx")).toEqual(["src/a.ts", "src/b.ts"]);
  });
});
