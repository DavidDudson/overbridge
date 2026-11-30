import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { localPersonas, sharedPersonas } from "../src/review-run";
import { changedFiles } from "../src/persona-guard";
import { PanelSource, selectPanel, type PersonaFile } from "../src/review-plan";
import { frontmatter } from "../src/persona-guard";

const put = (dir: string, entry: string, front: string) => {
  mkdirSync(join(dir, entry), { recursive: true });
  writeFileSync(join(dir, entry, "SKILL.md"), `---\nname: ${entry}\n${front}\n---\n`);
};

describe("persona folders", () => {
  test("persona-dirs reads only persona-* folders; the repo's local dir comes after it and wins on a shared name", () => {
    const shared = mkdtempSync(join(tmpdir(), "shared-"));
    const repo = mkdtempSync(join(tmpdir(), "repo-"));
    put(shared, "persona-house", 'guard-files: ["**/*.nope"]');
    put(shared, "persona-team-security", "extends: security");
    put(shared, "mob-review", "");
    put(repo, "house", 'guard-files: ["**/*.ts"]');

    const fromShared = sharedPersonas([shared, join(shared, "missing")]);
    expect(fromShared.map((p) => p.name)).toEqual(["house", "team-security"]);

    const builtIn: PersonaFile[] = [{ name: "security", source: PanelSource.Built, path: "/b/security/SKILL.md", front: frontmatter('---\nguard-files: ["**/*.ts"]\n---\n') }];
    const files = changedFiles("", ["src/a.ts"]);
    const panel = selectPanel({ exclude: [] }, builtIn, [...fromShared, ...localPersonas(repo)], files, false);
    expect(panel.personas.find((p) => p.name === "house")?.path).toBe(join(repo, "house", "SKILL.md"));
    expect(panel.personas.find((p) => p.name === "security")?.addenda).toEqual([join(shared, "persona-team-security", "SKILL.md")]);
  });
});
