import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const SCRIPT = join(import.meta.dir, "../.github/scripts/docs-allowlist.sh");

function run(files: string[]) {
  const root = mkdtempSync(join(tmpdir(), "docs-allow-"));

  for (const f of files) {
    mkdirSync(dirname(join(root, f)), { recursive: true });
    writeFileSync(join(root, f), "x\n");
  }

  const p = Bun.spawnSync(["bash", SCRIPT, root], { env: { ...process.env, DOCS_LEGACY: "/dev/null" } });

  return { code: p.exitCode, err: p.stderr.toString() };
}

describe("docs allow-list", () => {
  const table: [string, string[], number][] = [
    ["allowed files pass", ["docs/rust-style.md", "docs/gui/parity.json"], 0],
    ["no docs folder passes", [], 0],
    ["a new decision record fails", ["docs/decisions/x.md"], 1],
    ["an ADR fails", ["docs/adr-0001.md"], 1],
    ["a spike fails", ["docs/spikes/1-a.md"], 1],
    ["architecture notes fail", ["docs/architecture.md"], 1],
    ["a migration guide fails", ["docs/MIGRATING-3.0.md"], 1],
    ["an unlisted doc fails", ["docs/how-it-works.md"], 1],
  ];

  test.each(table)("%s", (_name, files, code) => {
    expect(run(files).code).toBe(code);
  });

  test("the message names the file", () => {
    expect(run(["docs/how-it-works.md"]).err).toContain("docs/how-it-works.md: not on the docs/ allow-list");
  });
});
