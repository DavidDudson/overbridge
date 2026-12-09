import { describe, expect, test } from "bun:test";
import { check, type HookInput } from "../src/guard";
import { WRAPPER_REASON, wrapperRefusal } from "../src/wrapper-refusal";
import { shellView } from "../src/shell-view";

const ctx = { root: "/w", ws: "ws1", home: "/home/u" };
const bash = (command: string): HookInput => ({ cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command } });

describe("wrapperRefusal", () => {
  test.each([
    "set -o pipefail; overbridge check app -- tsc | tail",
    "set -eo pipefail; overbridge check app -- vitest run a.ts 2>&1 | tail -20",
    "bash -o pipefail -c 'overbridge check app -- nx lint'",
    "bash -c 'set -o pipefail; overbridge check overbridge -- bun run typecheck 2>&1 | tail'",
    "sh -c 'overbridge status'",
    "zsh -c \"overbridge pr-checks app\"",
  ])("refuses %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toBe(WRAPPER_REASON);
  });

  test("names the native flags", () => {
    expect(WRAPPER_REASON).toContain("--quiet");
    expect(WRAPPER_REASON).toContain("--tail");
    expect(WRAPPER_REASON).toContain("--grep");
  });

  test.each([
    "overbridge check app --quiet -- vitest run a.ts",
    "overbridge check app --tail 30 -- tsc",
    "bash -c 'echo hi'",
    "set -o pipefail; echo hi | tail",
    'git commit -m "wrap it in set -o pipefail; overbridge check"',
  ])("allows %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toBeUndefined();
  });

  test("only wrappers around overbridge are refused", () => {
    expect(wrapperRefusal(shellView("set -o pipefail; ls | tail"), false)).toBeUndefined();
    expect(wrapperRefusal("overbridge check app -- tsc", true)).toBeUndefined();
  });
});
