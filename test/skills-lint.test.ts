import { describe, expect, test } from "bun:test";
import { lintSkills, formatProblem } from "../src/skills-lint";
import { spawnSync } from "node:child_process";

const persona = (name: string, over: { front?: string; body?: string } = {}) => `---
name: persona-${name}
description: "x"
disable-model-invocation: true
${over.front ?? 'guard-files: ["**/*.ts"]'}
---

# persona-${name}

## Guard

## Scope

## What you review

## Out of lane: do NOT report

${over.body ?? ""}

## Severity

## Output

{"persona":"persona-${name}","inScope":true,"findings":[]}
`;

const PANEL = "| Persona skill | Reviews | Guard |\n|---|---|---|\n| `persona-a` | x | y |\n";

function lint(files: Record<string, string>, exists: string[] = []): string[] {
  return lintSkills({ files: new Map(Object.entries(files)), exists: (p) => exists.includes(p) }).map(formatProblem);
}

const BASE = { "r/skills/mob-review/panel.md": PANEL, "r/skills/persona-a/SKILL.md": persona("a") };

describe("skills lint: links and pointers", () => {
  test("a good tree is clean", () => {
    expect(lint(BASE)).toEqual([]);
  });

  test("a relative link must exist: as a skill file, or as another path", () => {
    const files = { ...BASE, "r/skills/s/SKILL.md": "[a](other.md) [b](../mob-review/panel.md) [c](run.sh) [d](https://x.dev/y.md) [e](#sec) [f](gone.md#x)\n" };
    expect(lint(files, ["r/skills/s/run.sh"])).toEqual(["r/skills/s/SKILL.md:1: link target other.md does not exist", "r/skills/s/SKILL.md:1: link target gone.md does not exist"]);
  });

  test("a skill that tells the agent to wait on CI is refused, in prose or a code block", () => {
    const files = { ...BASE, "r/skills/s/SKILL.md": "Push, then run `overbridge ci wait`.\n```sh\noverbridge ci wait app --pr 1\n```\n`ci rerun` is fine\n" };
    expect(lint(files)).toEqual([
      "r/skills/s/SKILL.md:1: `ci wait` does not exist: end the flow at the push and leave CI to the watch",
      "r/skills/s/SKILL.md:3: `ci wait` does not exist: end the flow at the push and leave CI to the watch",
    ]);
  });

  test("links inside code fences are not checked", () => {
    expect(lint({ ...BASE, "r/skills/s/SKILL.md": "```\n[a](nope.md)\n```\n" })).toEqual([]);
  });

  test("a backticked sibling name must exist in some skill; repo docs in capitals are left alone", () => {
    const files = { ...BASE, "r/skills/s/SKILL.md": "see `gone.md`, `panel.md`, `CONTRIBUTING.md`, `SKILL.md`\n" };
    expect(lint(files)).toEqual(["r/skills/s/SKILL.md:1: `gone.md` is not a skill file"]);
  });
});

describe("skills lint: step references", () => {
  const skill = (body: string) => ({ ...BASE, "r/skills/s/SKILL.md": body, "r/skills/s/more.md": "## Step 2: later\n" });

  test("a Step N that some file of the skill defines is fine; one that none does is not", () => {
    const files = skill("## 1. First\n\nsee Step 1 and Step 2, not Step 9\n");
    expect(lint(files)).toEqual(["r/skills/s/SKILL.md:3: Step 9 is not defined in this skill (no \"## Step 9\" or \"## 9.\" heading)"]);
  });

  test("a step of another skill, named on the line, is not checked", () => {
    expect(lint(skill("## 1. First\n\n`mob-review` Step 7 proposes edits\n"))).toEqual([]);
  });
});

describe("skills lint: personas", () => {
  const one = (text: string, panel = PANEL) => ({ "r/skills/mob-review/panel.md": panel, "r/skills/persona-a/SKILL.md": text });

  test("name must match the folder and disable-model-invocation must be true", () => {
    const bad = persona("a").replace("name: persona-a", "name: persona-b").replace("disable-model-invocation: true", "");
    expect(lint(one(bad))).toEqual(expect.arrayContaining(["r/skills/persona-a/SKILL.md:2: name must be persona-a, found persona-b", expect.stringContaining("disable-model-invocation: true is required")]));
  });

  test("a built-in persona needs a guard key, and its values must parse", () => {
    expect(lint(one(persona("a", { front: "" })))).toEqual(["r/skills/persona-a/SKILL.md:1: no guard-* key: a built-in persona needs a machine guard (guard-paths or guard-files)"]);
    expect(lint(one(persona("a", { front: "guard-files: nope" })))).toEqual(["r/skills/persona-a/SKILL.md:1: guard-files: not valid JSON"]);
    expect(lint(one(persona("a", { front: 'guard-files: ["a"]\nguard-bogus: 1' })))).toEqual(["r/skills/persona-a/SKILL.md:1: unknown guard key guard-bogus"]);
  });

  test("sections must all be there, in order", () => {
    const text = persona("a").replace("## Scope\n\n", "");
    expect(lint(one(text))).toEqual(['r/skills/persona-a/SKILL.md:1: missing section "## Scope"']);
    const swapped = persona("a").replace("## Guard", "## TMP").replace("## Scope", "## Guard").replace("## TMP", "## Scope");
    expect(lint(one(swapped))[0]).toContain('section "Scope" is out of order');
  });

  test("the Output line must name the persona", () => {
    const text = persona("a").replace('"persona":"persona-a"', '"persona":"persona-z"');
    expect(lint(one(text))[0]).toContain('must name "persona":"persona-a"');
  });

  test("panel.md and the persona folders must agree", () => {
    expect(lint(one(persona("a"), "| x |\n"))).toEqual(["r/skills/persona-a/SKILL.md:1: no row for persona-a in r/skills/mob-review/panel.md"]);
    expect(lint(one(persona("a"), `${PANEL}| \`persona-gone\` | x | y |\n`))).toEqual(["r/skills/mob-review/panel.md:4: row for persona-gone but no such persona skill"]);
  });

  test("a link to a shared file named persona-* is not a persona reference", () => {
    const files = { ...one(persona("a", { body: "rules: [common](../mob-review/persona-common.md)" })), "r/skills/mob-review/persona-common.md": "# Rules\n" };
    expect(lint(files)).toEqual([]);
  });

  test("a persona named in the body must exist", () => {
    expect(lint(one(persona("a", { body: "belongs to persona-ghost" })))).toEqual([expect.stringContaining("persona-ghost does not exist")]);
  });

  test("a persona outside the linted files counts when the caller knows it", () => {
    const files = new Map(Object.entries(one(persona("a", { body: "belongs to persona-ui" }))));
    expect(lintSkills({ files, exists: () => false, knownPersonas: new Set(["persona-ui"]) })).toEqual([]);
  });

  test("an addendum needs no guard, sections, output line or panel row, but its references must exist", () => {
    const addendum = "---\nname: persona-team-a\ndescription: x\ndisable-model-invocation: true\nextends: a\n---\n\n# Team additions to persona-a\n\n1. Rule, see persona-ghost.\n";
    expect(lint({ ...BASE, "r/skills/persona-team-a/SKILL.md": addendum })).toEqual([expect.stringContaining("persona-ghost does not exist")]);
    expect(lint({ ...BASE, "r/skills/persona-team-b/SKILL.md": addendum.replace("persona-team-a", "persona-team-b").replace("extends: a", "extends: b") })).toEqual(
      expect.arrayContaining(["r/skills/persona-team-b/SKILL.md:1: extends b, but persona-b does not exist"]),
    );
  });
});

test("the real skills are clean (dogfood)", () => {
  const r = spawnSync("bun", ["src/cli.ts", "skills", "lint", "plugin", "plugin-review"], { encoding: "utf8" });
  expect(r.stdout).toContain("clean");
  expect(r.status).toBe(0);
});
