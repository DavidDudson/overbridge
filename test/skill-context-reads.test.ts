import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";

const read = (p: string) => readFileSync(new URL(`../plugin/skills/${p}`, import.meta.url), "utf8");

/** A line that runs a GitHub read as a command (prose naming one, as a thing never to run, is fine). */
const GH_READ = /^\s*(gh api|gh pr view|gh run view|overbridge gh pr-state)\b/m;

const SKILLS = ["resolve-feedback/SKILL.md", "merge-main/SKILL.md", "ship-pr/ci.md"];

test.each(SKILLS)("%s reads PR state from the cached bundle, not from gh", (path) => {
  const text = read(path);
  expect(text).not.toMatch(GH_READ);
  expect(text).toContain("overbridge pr context");
});

test("resolve-feedback uses --fresh only for a stale bundle and keeps replies audited and bot-only", () => {
  const text = read("resolve-feedback/SKILL.md");
  expect(text).toContain("Add `--fresh` only when the bundle is stale");
  expect(text).toContain("overbridge pr reply <threadId>");
  expect(text).toContain("overbridge pr resolve <threadId>");
  expect(text).toContain("Never resolve a human reviewer's thread.");
});

test("resolve-feedback takes its conflict files from the bundle and merges through merge-main", () => {
  const text = read("resolve-feedback/SKILL.md");
  expect(text).toContain("CONFLICTS in");
  expect(text).toContain("merge-main");
});
