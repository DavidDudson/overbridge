import { describe, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const RULES = ["native-tool-arg-kind", "native-tool-error-call", "native-tool-example"];

/** The rule names oxlint reports for `source`, with the plugin loaded from tools/oxlint/overbridge. */
function reported(source: string): string[] {
  const dir = mkdtempSync(join(tmpdir(), "oxlint-overbridge-"));
  const cfg = join(dir, "oxlintrc.json");

  writeFileSync(cfg, JSON.stringify({ jsPlugins: [{ name: "overbridge", specifier: join(root, "tools/oxlint/overbridge/index.ts") }], rules: Object.fromEntries(RULES.map((r) => ["overbridge/" + r, "error"])) }));
  writeFileSync(join(dir, "fixture.ts"), source);
  const ran = Bun.spawnSync({ cmd: [join(root, "node_modules/.bin/oxlint"), "-c", cfg, "--format", "json", join(dir, "fixture.ts")], stdout: "pipe", stderr: "pipe" });
  const out: { diagnostics: { code: string }[] } = JSON.parse(ran.stdout.toString());

  return out.diagnostics.map((d) => d.code).filter((c) => c.startsWith("overbridge(")).map((c) => c.slice("overbridge(".length, -1));
}

describe("overbridge oxlint plugin", () => {
  test("a table that follows the conventions is clean", () => {
    const ok = `
      const flag = (n: string, d: string, t = "string", e?: unknown) => ({ n, d, t, e });
      const word = (n: string, d: string) => ({ n, d });
      const idWord = (n: string, d: string) => ({ n, d, numeric: true });
      flag("hours", "Window", "number", 24);
      flag("phase", "Phases", "list", ["a"]);
      idWord("id", "Item id");
      word("repo", "Repo");
      const p = { name: "numbers", description: "n", rest: true, numeric: true, example: [1] };
      function toArgv() { const eg = "x"; const bad = () => ({ why: "m." + eg }); return { why: "must be a string." + eg, bad, p }; }
    `;

    expect(reported(ok)).toEqual([]);
  });

  test("an id declared as a plain word, and a number flag left a string", () => {
    expect(reported('word("id", "Item id");')).toEqual(["native-tool-arg-kind"]);
    expect(reported('flag("hours", "Window");')).toEqual(["native-tool-arg-kind"]);
    expect(reported('flag("pr", "PR", "string");')).toEqual(["native-tool-arg-kind"]);
    expect(reported('const p = { name: "numbers", description: "n", example: [1] };')).toEqual(["native-tool-arg-kind"]);
  });

  test("a number or list flag, or a rest positional, without an example", () => {
    expect(reported('flag("hours", "Window", "number");')).toEqual(["native-tool-example"]);
    expect(reported('flag("phase", "Phases", "list");')).toEqual(["native-tool-example"]);
    expect(reported('const p = { name: "paths", description: "n", rest: true };')).toEqual(["native-tool-example"]);
  });

  test("a refusal in toArgv without a working call; other functions are left alone", () => {
    expect(reported('function toArgv() { return { why: "unknown argument" }; }')).toEqual(["native-tool-error-call"]);
    expect(reported('function toArgs() { return { why: "unknown argument" }; }')).toEqual([]);
  });
});
