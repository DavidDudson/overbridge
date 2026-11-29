import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";

const read = (p: string) => readFileSync(new URL(`../plugin/skills/${p}`, import.meta.url), "utf8");

test("resolve-feedback never asks CodeRabbit to review again", () => {
  const text = read("resolve-feedback/SKILL.md");
  expect(text).not.toMatch(/gh pr comment[^\n]*@coderabbitai review/);
  expect(text).toContain("Never post `@coderabbitai review` after a push");
});

test("ship-pr asks CodeRabbit at most once and never after a later push", () => {
  const text = read("ship-pr/feedback.md");
  expect(text.match(/@coderabbitai review/g)?.length).toBe(2);
  expect(text).toContain("Never ask again after a later push");
  expect(text).not.toContain("post `@coderabbitai review` again");
});
