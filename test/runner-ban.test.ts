import { expect, test } from "bun:test";
import { check } from "../src/guard";
import { runnerRefusal } from "../src/runner-ban";

test("refuses package runners", () => {
  for (const cmd of ["npx vitest", "bunx oxlint", "pnpx foo", "pnpm dlx x", "yarn dlx x", "bun x y", "npm exec z", "cd a && npx tsc", "CI=1 nice -n 5 bunx tsc", "sh -c 'npx tsc'", "/usr/bin/npx tsc", "timeout 9 npx tsc", "echo $(npx x)", "a; bunx x", "a | npx x", "x\nnpx y", "timeout 9s npx x", "env -u X npx x"]) {
    expect(runnerRefusal(cmd)).toContain("ask the user");
  }
});

test("guard blocks a runner", () => {
  const input = { cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command: "npx vitest run a.test.ts" } };

  expect(check(input, { root: "/w", ws: "ws1", home: "/home/u" })).toContain("ask the user");
});

test("allows commands that only mention runners", () => {
  for (const cmd of ["git commit -m 'ban npx and bunx'", "rg npx src", "echo bunx", "tsc --noEmit", "bun test", "pnpm exec tsc", "git commit -m 'fix: x; npx is banned'", "rg \"foo|npx\" src", "bun test"]) {
    expect(runnerRefusal(cmd)).toBeUndefined();
  }
});
