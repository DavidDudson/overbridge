import { expect, test } from "bun:test";
import { check } from "../src/guard";
import { TITLE_MAX, titleRefusal } from "../src/title-limit";

const long = "x".repeat(TITLE_MAX + 1);
const ok = "x".repeat(TITLE_MAX);

test("refuses a PR title or commit subject over the limit", () => {
  for (const cmd of [`gh pr create --draft --title "${long}" --body b`, `gh pr edit 5 --title="${long}"`, `gh pr create -t '${long}'`, `git commit -m "${long}"`, `git commit -m "${long}\n\nbody"`, `cd a && git commit --message "${long}"`]) {
    expect(titleRefusal(cmd)).toContain(String(TITLE_MAX));
  }
});

test("allows titles within the limit, a long body, and commands that only mention one", () => {
  for (const cmd of [`gh pr create --title "${ok}" --body "${long}"`, `git commit -m "${ok}" -m "${long}"`, `git commit -F msg.txt`, `echo "${long}"`, `rg "${long}" src`, "gh pr view 5"]) {
    expect(titleRefusal(cmd)).toBeUndefined();
  }
});

test("the guard blocks an over-long PR title", () => {
  const input = { cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command: `gh pr create --title "${long}"` } };

  expect(check(input, { root: "/w", ws: "ws1", home: "/home/u" })).toContain("characters");
});
