import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { recordHistory } from "../src/agent-hook";
import { bashPattern, enrichCall, failureClass, outputSize, scriptProfile } from "../src/bash-pattern";
import { failureMarker } from "../src/check-pass";
import { type ClaudeRecord, fileStore } from "../src/history";

describe("bashPattern", () => {
  test.each<[string, string]>([
    ["git status", "git status"],
    ["git add -A && git commit -m 'fix: thing'", "git add -A && git commit -m S"],
    ["rg -n 'foo bar' src/a.ts src/b.ts", "rg -n S P.ts+"],
    ["sed -n '1,40p' src/history.ts", "sed -n S P.ts"],
    ["cd /tmp/x && ls -la", "cd P && ls -la"],
    ["gh api repos/a/b/pulls/12 --jq .title", "gh api P --jq A"],
    ["gh pr view 123 --json title", "gh pr view N --json A"],
    ["git show abc1234def --stat", "git show H --stat"],
    ["overbridge check pioneer -- bunx nx run web:test --skip-nx-cache", "overbridge check A -- bunx nx run A:test --skip-nx-cache"],
    ["bash -c 'git status && git log -3'", "bash -c [git status && git log N]"],
    ["curl -s https://example.com/x?token=abc | jq .a", "curl -s URL | jq A"],
    ["FOO=1 BAR=2 bun test test/a.test.ts", "bun test P.ts"],
    ["for f in a.ts b.ts; do rg x $f; done", "for A in P.ts+ ; do rg A $ ; done"],
  ])("%s", (command, pattern) => expect(bashPattern(command).pattern).toBe(pattern));

  test("counts commands and pipes", () => {
    expect(bashPattern("a | b | c && d")).toMatchObject({ segs: 4, pipes: 2 });
    expect(bashPattern("ls")).toMatchObject({ segs: 1, pipes: 0 });
  });

  test("drops heredoc data and message values, so no text reaches the pattern", () => {
    const pattern = bashPattern("git commit -F - <<'EOF'\nsecret-token-abc\nEOF").pattern;

    expect(pattern).not.toContain("secret");
    expect(bashPattern("git commit -m 'API_KEY=hunter2'").pattern).not.toContain("hunter2");
  });

  test("never keeps a secret passed as a value", () => {
    expect(bashPattern("curl -H 'Authorization: Bearer abc123' --token=zzz https://x.test").pattern).toBe("curl -H S --token URL");
  });

  test("a password glued to a flag or after a colon never reaches the pattern", () => {
    expect(bashPattern("mysql -pHunter2 db").pattern).not.toContain("Hunter2");
    expect(bashPattern("curl -u admin:hunter2 https://x.test").pattern).not.toContain("hunter2");
    expect(bashPattern("bunx nx run web:test").pattern).toContain("A:test");
  });

  test("blank lines and trailing operators join nothing", () => {
    expect(bashPattern("ls\n\n\npwd;").pattern).toBe("ls ; pwd");
    expect(bashPattern("").pattern).toBe("");
  });

  test("a long pattern is cut", () => {
    expect(bashPattern(Array.from({ length: 80 }, (_, i) => `cmd${i} -a`).join(" && ")).pattern.length).toBeLessThanOrEqual(200);
  });
});

describe("scriptProfile", () => {
  test("a python heredoc that rewrites JSON", () => {
    const body = "import json\nimport pathlib\nfor p in pathlib.Path('c').glob('*.json'):\n  d = json.load(open(p))\n  d['x'] = 1\n  p.write_text(json.dumps(d))\n";

    expect(scriptProfile(`python3 - <<'EOF'\n${body}EOF`)).toEqual({ interp: "python3", bytes: body.length - 1, imports: ["json", "pathlib"], reads: expect.any(Number), writes: 1, json: true });
  });

  test("a node -e snippet", () => {
    expect(scriptProfile(`node -e "const fs = require('node:fs'); console.log(fs.readFileSync('a'))"`)).toMatchObject({ interp: "node", imports: ["fs"], reads: 1, writes: 0 });
  });

  test("a script file is named, not read", () => {
    expect(scriptProfile("python3 tools/x.py --flag")).toEqual({ interp: "python3", bytes: 0, imports: [], reads: 0, writes: 0 });
  });

  test("not an interpreter, or a module run", () => {
    expect(scriptProfile("git status")).toBeUndefined();
    expect(scriptProfile("python3 -m pytest")).toBeUndefined();
  });

  test("keeps module names only", () => {
    const profile = scriptProfile("python3 -c \"import os, sys\nfrom collections import Counter\nprint('secret text')\"");

    expect(JSON.stringify(profile)).not.toContain("secret");
    expect(profile?.imports).toEqual(["os", "collections"]);
  });
});

describe("outputSize", () => {
  test("a Bash response", () => {
    expect(outputSize({ stdout: "a\nb\nc\n", stderr: "xy" })).toEqual({ out: 6, err: 2, lines: 3 });
  });

  test("text blocks and strings", () => {
    expect(outputSize({ content: [{ type: "text", text: "hello\nworld" }] })).toEqual({ out: 11, err: 0, lines: 2 });
    expect(outputSize("abc")).toEqual({ out: 3, err: 0, lines: 1 });
  });

  test("no response", () => {
    expect(outputSize(undefined)).toBeUndefined();
    expect(outputSize(42)).toBeUndefined();
  });
});

describe("failureClass", () => {
  test.each<[string, string]>([
    ["Exit code 127\nbash: foo: command not found", "exit 127: command not found"],
    ["Exit code 1\nrg: x: No such file or directory (os error 2)", "exit 1: no such file"],
    ["Exit code 2\nerror: unknown option '--days'", "exit 2: bad flag"],
    ["PreToolUse:Bash hook error: [overbridge guard]: blocked", "error: refused"],
    ["Exit code 1\nsomething odd", "exit 1: other"],
  ])("%s", (error, cls) => expect(failureClass(error)).toBe(cls));

  test.each<[string, string]>([
    ["Exit code 1\nFAIL x not found\noverbridge check failed [test]", "exit 1: check test"],
    ["Exit code 2\n...\noverbridge check failed [lint unchanged]", "exit 2: check lint unchanged"],
  ])("a failed overbridge check names what failed: %s", (error, cls) => expect(failureClass(error)).toBe(cls));

  test("the hook reads what failureMarker prints", () => {
    expect(failureClass(`Exit code 124\n${failureMarker("timeout", false)}`)).toBe("exit 124: check timeout");
    expect(failureClass(`Exit code 1\n${failureMarker("test", true)}`)).toBe("exit 1: check test unchanged");
  });

  test("an interruption", () => expect(failureClass("whatever", true)).toBe("interrupted"));

  test("never carries the message", () => expect(failureClass("Exit code 1\npassword hunter2 not found")).toBe("exit 1: not found"));
});

describe("enrichCall", () => {
  const rec = (event: ClaudeRecord["event"]): ClaudeRecord => ({ kind: "claude", at: 1, event, tool: "Bash", id: "t1" });

  test("the start carries pattern, chain counts and script", () => {
    const r = rec("PreToolUse");

    enrichCall(r, { tool_input: { command: "python3 -c \"import json\" | head" } });
    expect(r).toMatchObject({ pattern: "python3 -c S | head", segs: 2, pipes: 1, script: { interp: "python3", json: true } });
  });

  test("the end carries size, the failure its class", () => {
    const ok = rec("PostToolUse");
    const bad = rec("PostToolUseFailure");

    enrichCall(ok, { tool_response: { stdout: "abc", stderr: "" } });
    enrichCall(bad, { error: "Exit code 1\nnot found" });
    expect(ok).toMatchObject({ out: 3, lines: 1 });
    expect(bad.fail).toBe("exit 1: not found");
  });

  test("a payload it cannot read leaves the record alone", () => {
    const r = rec("PreToolUse");

    enrichCall(r, { tool_input: { command: 42 } });
    expect(r).toEqual(rec("PreToolUse"));
  });
});

describe("recordHistory", () => {
  let dir: string;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "overbridge-pattern-"));
  });

  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("writes the pattern on the start and the size and class on the end", () => {
    const store = fileStore(dir);
    const base = { tool_name: "Bash", tool_use_id: "t1", tool_input: { command: "rg -n foo src/a.ts" } };

    recordHistory("w", { ...base, hook_event_name: "PreToolUse" }, store, 1000, dir);
    recordHistory("w", { ...base, hook_event_name: "PostToolUse", tool_response: { stdout: "a\nb\n", stderr: "" } }, store, 2000, dir);
    recordHistory("w", { ...base, tool_use_id: "t2", hook_event_name: "PostToolUseFailure", error: "Exit code 2\nunknown option" }, store, 3000, dir);

    const [pre, post, failed] = store.read("w", 0);

    expect(pre).toMatchObject({ event: "PreToolUse", label: "rg", pattern: "rg -n A P.ts" });
    expect(post).toMatchObject({ event: "PostToolUse", out: 4, lines: 2 });
    expect(failed).toMatchObject({ event: "PostToolUseFailure", fail: "exit 2: bad flag" });
    expect(JSON.stringify([pre, post, failed])).not.toContain("foo");
  });
});
