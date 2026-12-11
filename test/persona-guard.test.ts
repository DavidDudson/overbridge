import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { packageRoot } from "../src/paths";
import { changedFiles, type ChangedFile, frontmatter, isTestFile, matchGuard, parseGuard, type PersonaGuard } from "../src/persona-guard";

const fm = (front: Record<string, string>) => new Map(Object.entries(front));

const guardOf = (front: Record<string, string>): PersonaGuard => {
  const { guard, errors } = parseGuard(fm(front));
  expect(errors).toEqual([]);

  return guard;
};

const file = (path: string, ...lines: string[]): ChangedFile => ({ path, lines });
const ctx = { hasItem: true };

describe("frontmatter", () => {
  test("reads key: value lines of the leading block only", () => {
    const text = '---\nname: persona-x\ndescription: "a: b"\nguard-files: ["**/*.ts"]\n---\n\nkey: not me\n';
    expect(Object.fromEntries(frontmatter(text))).toEqual({ name: "persona-x", description: '"a: b"', "guard-files": '["**/*.ts"]' });
    expect(frontmatter("# no block\nkey: v").size).toBe(0);
  });
});

describe("parseGuard", () => {
  test("no guard keys is an undeclared guard that always runs", () => {
    const guard = guardOf({ name: "x" });
    expect(guard.declared).toBe(false);
    expect(matchGuard(guard, [], ctx).run).toBe(true);
  });

  test("extends names the persona an addendum adds to, and is no guard", () => {
    const guard = guardOf({ extends: "persona-ui" });
    expect(guard.extends).toBe("ui");
    expect(guard.declared).toBe(false);
    expect(parseGuard(fm({ extends: "Not A Name" })).errors).toEqual(["extends: expected a persona name"]);
  });

  test("panel-model is default, sonnet or unset", () => {
    expect(guardOf({}).model).toBeUndefined();
    expect(guardOf({ "panel-model": "sonnet" }).model).toBe("sonnet");
    expect(guardOf({ "panel-model": "default" }).model).toBe("default");
  });

  test("reports each value that is not what its key takes", () => {
    const { errors } = parseGuard(
      fm({
        "guard-files": "**/*.ts",
        "guard-lines": '"("',
        "guard-tests": '"sometimes"',
        "guard-min-lines": "0",
        "guard-exclude": "[1]",
        "panel-model": "gpt",
      }),
    );

    expect(errors.map((e) => e.split(":")[0])).toEqual(["guard-files", "guard-exclude", "panel-model", "guard-lines", "guard-tests", "guard-min-lines"]);
  });
});

describe("changedFiles", () => {
  const patch = [
    "diff --git a/src/a.ts b/src/a.ts",
    "--- a/src/a.ts",
    "+++ b/src/a.ts",
    "@@ -1,2 +1,2 @@",
    " keep",
    "-old line",
    "+new line",
    "diff --git a/dir with space/b.ts b/dir with space/b.ts",
    "--- a/dir with space/b.ts",
    "+++ b/dir with space/b.ts",
    "@@ -1 +1 @@",
    "-x",
    "+y",
    "",
  ].join("\n");

  test("gives each listed file its added and removed lines, headers excluded", () => {
    expect(changedFiles(patch, ["src/a.ts", "dir with space/b.ts", "bin.png"])).toEqual([
      { path: "src/a.ts", lines: ["old line", "new line"] },
      { path: "dir with space/b.ts", lines: ["x", "y"] },
      { path: "bin.png", lines: [] },
    ]);
  });
});

describe("matchGuard", () => {
  const ts = guardOf({ "guard-files": '["**/*.ts"]', "guard-tests": '"exclude"', "guard-lines": '"catch|throw"' });

  test("a file match with a matching changed line runs", () => {
    expect(matchGuard(ts, [file("src/a.ts", "} catch (e) {")], ctx).run).toBe(true);
  });

  test("a file match with no matching line is skipped, and says why", () => {
    expect(matchGuard(ts, [file("src/a.ts", "const x = 1")], ctx)).toEqual({ run: false, reason: "no changed line matches its guard" });
  });

  test("tests are left out of exclude and are all of only", () => {
    expect(matchGuard(ts, [file("src/a.test.ts", "throw new Error()")], ctx).run).toBe(false);
    const only = guardOf({ "guard-files": '["**/*.ts"]', "guard-tests": '"only"' });
    expect(matchGuard(only, [file("src/a.ts", "x")], ctx).run).toBe(false);
    expect(matchGuard(only, [file("src/a.spec.ts", "x")], ctx).run).toBe(true);
  });

  test("guard-exclude removes candidates", () => {
    const g = guardOf({ "guard-files": '["**/*"]', "guard-exclude": '["**/*.md"]' });
    expect(matchGuard(g, [file("README.md", "x")], ctx).run).toBe(false);
    expect(matchGuard(g, [file("README.md", "x"), file("a.ts", "x")], ctx).run).toBe(true);
  });

  test("a path match alone is enough, whatever the lines say", () => {
    const g = guardOf({ "guard-paths": '[".github/workflows/**"]', "guard-files": '["**/*.ts"]', "guard-lines": '"zzz"' });
    expect(matchGuard(g, [file(".github/workflows/ci.yml", "x")], ctx).run).toBe(true);
  });

  test("no changed file matching is skipped", () => {
    expect(matchGuard(ts, [file("README.md", "catch")], ctx)).toEqual({ run: false, reason: "no changed file matches its guard" });
  });

  test("a minimum of changed lines", () => {
    const g = guardOf({ "guard-min-lines": "3" });
    expect(matchGuard(g, [file("a.ts", "1", "2")], ctx).reason).toBe("only 2 changed lines (needs 3)");
    expect(matchGuard(g, [file("a.ts", "1", "2"), file("b.ts", "3")], ctx).run).toBe(true);
  });

  test("a persona that needs a work item is skipped without one", () => {
    const g = guardOf({ "guard-item": "true" });
    expect(matchGuard(g, [file("a.ts", "x")], { hasItem: false }).run).toBe(false);
    expect(matchGuard(g, [file("a.ts", "x")], ctx).run).toBe(true);
  });

  test("a bad regex is an error, and the guard still parses", () => {
    expect(parseGuard(fm({ "guard-lines": '"("' })).errors).toHaveLength(1);
  });
});

describe("test files", () => {
  test.each(["a.test.ts", "src/a.spec.tsx", "pkg/x_test.go", "test/a.ts", "app/__tests__/a.ts", "src/test/FooTest.kt", "src/FooIT.java", "tests/e2e/a.ts"])("%s is a test file", (p) => {
    expect(isTestFile(p)).toBe(true);
  });

  test.each(["src/a.ts", "src/contest.ts", "src/latest/a.ts", "README.md"])("%s is not", (p) => {
    expect(isTestFile(p)).toBe(false);
  });
});

describe("the built-in personas", () => {
  const dir = join(packageRoot(), "plugin-review", "skills");
  const personas = readdirSync(dir).filter((d) => d.startsWith("persona-"));

  const load = (name: string) => parseGuard(frontmatter(readFileSync(join(dir, name, "SKILL.md"), "utf8")));

  test("every one declares a guard that parses cleanly", () => {
    expect(personas.length).toBeGreaterThan(15);

    for (const name of personas) {
      const { guard, errors } = load(name);
      expect(errors, name).toEqual([]);
      expect(guard.declared, name).toBe(true);
      expect(guard.extends, name).toBeUndefined();
    }
  });

  const runs = (diff: ChangedFile[]) => personas.filter((n) => matchGuard(load(n).guard, diff, ctx).run).map((n) => n.replace("persona-", ""));

  test("a docs-only diff runs almost nothing", () => {
    // only the work-item check, which a diff cannot rule out
    expect(runs([file("docs/guide.md", "words")])).toEqual(["ac-check"]);
  });

  test("a workflow diff runs the actions and shell personas", () => {
    const got = runs([file(".github/workflows/ci.yml", "run: echo $(date)")]);
    expect(got).toEqual(expect.arrayContaining(["github-actions", "shell"]));
    expect(got).not.toContain("typing");
  });

  test("a TypeScript source diff with a catch runs the code personas, not the infra ones", () => {
    const got = runs([file("src/app.ts", "try { x() } catch (e) {}")]);
    expect(got).toEqual(expect.arrayContaining(["structure", "failure-paths"]));
    expect(got).not.toContain("security");
    expect(got).not.toContain("production-protector");
    expect(got).not.toContain("github-actions");
    expect(got).not.toContain("database");
  });

  test.each(["el.innerHTML = html", "const token = req.headers.authorization", "spawnSync(cmd)", "const data = JSON.parse(body)", "await fetch(url)", "localStorage.setItem(k, v)"])("security runs on the changed line %j", (line) => {
    expect(runs([file("src/app.ts", line)])).toContain("security");
  });

  test("security skips plain logic and test files, and still runs on config", () => {
    expect(runs([file("src/app.ts", "const total = items.reduce((a, b) => a + b, 0)")])).not.toContain("security");
    expect(runs([file("src/app.test.ts", "el.innerHTML = html")])).not.toContain("security");
    expect(runs([file(".env.local", "X=1")])).toContain("security");
  });

  test.each(["if (flags.newCheckout) {", "const timeoutMs = 5000", "await db.delete(rows)", "process.env.API_URL"])("production-protector runs on the changed line %j", (line) => {
    expect(runs([file("src/app.ts", line)])).toContain("production-protector");
  });

  test("production-protector skips plain logic and docs, and runs on deploy, migration and manifest files", () => {
    expect(runs([file("src/app.ts", "const total = items.reduce((a, b) => a + b, 0)")])).not.toContain("production-protector");
    expect(runs([file("docs/flags.md", "flag default")])).not.toContain("production-protector");
    expect(runs([file("db/migrations/V2__x.sql", "select 1")])).toContain("production-protector");
    expect(runs([file("infra/main.tf", "x = 1")])).toContain("production-protector");
    expect(runs([file("package.json", '"name": "x"')])).toContain("production-protector");
  });

  test("tests runs only when a test file changed", () => {
    expect(runs([file("src/app.ts", "const x = 1")])).not.toContain("tests");
    expect(runs([file("src/app.test.ts", "expect(x).toBe(1)")])).toContain("tests");
    expect(runs([file("src/app.ts", "const x = 1"), file("src/FooTest.kt", "assertEquals(1, x)")])).toContain("tests");
  });

  test.each(["// why", "  /* note */", " * @param x", "# note", "<!-- note -->", 'x = 1 // why', 'x = 1  # why', '"""doc"""'])("readability runs on the changed line %j", (line) => {
    expect(runs([file("src/app.ts", line)])).toContain("readability");
  });

  test.each(["const x = 1", "const url = \"http://a\"", "const n = a.#priv", "echo $#"])("readability skips the code-only line %j", (line) => {
    expect(runs([file("src/app.ts", line)])).not.toContain("readability");
  });

  test("readability skips a diff of non-source files with comment lines", () => {
    expect(runs([file("notes.txt", "// why")])).not.toContain("readability");
  });

  test("a skill diff runs the skills persona", () => {
    expect(runs([file("plugin/skills/x/SKILL.md", "text")])).toContain("skills");
  });
});
